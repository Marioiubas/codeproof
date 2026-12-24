//! Which test of the source a runner's result is about.
//!
//! Runners name tests in many ways, and two tests may share a name. Each
//! result is given to the test it fits best, by the file, package, module,
//! class or suite it names: a test that did not run must not take the pass
//! of another one with its name. A result that fits several tests equally
//! credits none of them. Counting does not help: one test has several
//! results when it is run twice, reported twice or called with other
//! arguments.

mod places;
pub(crate) use places::is_for_one_platform;

use crate::language::Language;
use crate::model::{LocatedResult, ObservedTests, TestCase, TestKind};
use crate::observed::Observation;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// One result, whatever it was read from.
struct Seen<'a> {
    name: &'a str,
    file: &'a str,
    within: &'a [String],
    suites: &'a [String],
    line: Option<usize>,
    outcome: Outcome,
    times: usize,
}

/// What each test of the source did, by its place in the list given.
pub struct Matches {
    by_test: Vec<Observation>,
    /// Why a result does not count for a test, where that is known.
    why: BTreeMap<usize, &'static str>,
    index: HashMap<(String, usize, String), usize>,
}

impl Matches {
    /// What `test` did. A test that is not in the list was not observed.
    pub fn of(&self, test: &TestCase) -> Observation {
        self.index
            .get(&(test.file.clone(), test.line, test.name.clone()))
            .map_or(Observation::NotObserved, |&i| self.by_test[i])
    }

    /// What keeps `test` from being credited, beyond [`Matches::of`].
    pub fn why(&self, test: &TestCase) -> Option<&'static str> {
        let i = self
            .index
            .get(&(test.file.clone(), test.line, test.name.clone()))?;
        self.why.get(i).copied()
    }
}

/// Whether relative paths in the results start at the repository's root.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rooted {
    Yes,
    No,
    Unknown,
}

/// Matches `obs` against every test of the source.
pub fn match_results(obs: &ObservedTests, tests: &[TestCase]) -> Matches {
    match_results_in(None, obs, tests)
}

/// [`match_results`] for a project in `root`. Its files say which of the
/// results are about code that is not among `tests`: an excluded file, a
/// package of its own, a class that inherits the test or does not.
pub fn match_results_in(root: Option<&Path>, obs: &ObservedTests, tests: &[TestCase]) -> Matches {
    match_results_of(root, None, obs, tests)
}

const SUBTESTS_SKIPPED: &str = "every subtest was skipped";
const SUBTESTS_UNKNOWN: &str = "subtests were skipped, and the output does not say whether any ran";
const OTHER_SUITE: &str = "its result names another suite";
const OTHER_FILE: &str = "its result names no file, and a test of another file can have its title";

/// [`match_results_in`] for results of `command`, which says how Go files
/// with build constraints were built.
pub fn match_results_of(
    root: Option<&Path>,
    command: Option<&str>,
    obs: &ObservedTests,
    tests: &[TestCase],
) -> Matches {
    let langs: Vec<Option<Language>> = tests
        .iter()
        .map(|t| Language::from_path(Path::new(&t.file)))
        .collect();
    let seen = all_results(obs);
    let tree = Tree::new(root, command, obs, &seen, tests, &langs);
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_line: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut patterns: Vec<(usize, Vec<String>)> = Vec::new();
    for (i, t) in tests.iter().enumerate() {
        by_line.entry(t.line).or_default().push(i);
        let mut names = vec![squeeze(&t.name)];
        names.extend(t.titles.iter().map(|s| squeeze(s)));
        names.extend(t.reported_as.iter().map(|s| squeeze(s)));
        for n in names.into_iter().collect::<BTreeSet<_>>() {
            by_name.entry(n).or_default().push(i);
        }
        if let Some(p) = title_pattern(t) {
            patterns.push((i, p));
        }
    }
    let rooted = rooted(&seen, tests, &tree);
    // Which tests each result fits best.
    let fits: Vec<(BTreeSet<usize>, Option<&str>)> = seen
        .iter()
        .map(|r| {
            let mut candidates: BTreeSet<usize> = BTreeSet::new();
            if is_subtest(r) && r.line.is_some() {
                return (candidates, None);
            }
            for key in keys(r.name) {
                candidates.extend(by_name.get(&key).into_iter().flatten());
            }
            if let Some(line) = r.line {
                candidates.extend(by_line.get(&line).into_iter().flatten());
            }
            if candidates.is_empty() {
                candidates.extend(
                    patterns
                        .iter()
                        .filter(|(_, p)| fits_pattern(&squeeze(r.name), p))
                        .map(|(i, _)| *i),
                );
            }
            best(r, &candidates, tests, &langs, rooted, &tree)
        })
        .collect();

    let mut own: Vec<Own> = vec![Own::default(); tests.len()];
    let mut shared: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (r, (fit, weak)) in fits.into_iter().enumerate() {
        let mut fit: Vec<usize> = fit.into_iter().collect();
        // What ran is none of those that the source says are skipped.
        if fit.len() > 1
            && seen[r].outcome != Outcome::Ignored
            && fit.iter().any(|&t| !tests[t].skipped)
        {
            fit.retain(|&t| !tests[t].skipped);
        }
        match fit[..] {
            [] => {}
            [t] if weak.is_some() => {
                own[t].weak.push(r);
                own[t].against = weak;
            }
            [t] => own[t].sure.push(r),
            _ => shared.entry(fit).or_default().push(r),
        }
    }
    skipped_subtests(root, &seen, tests, &langs, rooted, &tree, &mut own);
    let hollow = hollow_passes(&seen);
    let mut why = BTreeMap::new();
    let mut by_test = Vec::with_capacity(tests.len());
    for (i, o) in own.iter().enumerate() {
        let itself = || places::asserts_itself(root, &tests[i], langs[i]);
        let (said, because) = o.says(&seen, &hollow, itself);
        by_test.push(said);
        why.extend(because.map(|b| (i, b)));
    }
    for (members, rs) in &shared {
        let Some(said) = of_several(members, rs, &seen, tests, &tree) else {
            continue;
        };
        for &t in members {
            // One with results of its own needs no others.
            if own[t].is_empty() && !tests[t].skipped {
                by_test[t] = match by_test[t] {
                    Observation::NotObserved => said,
                    before if before == said => said,
                    _ => Observation::Ambiguous,
                };
            }
        }
    }
    unnamed_invocations(&seen, tests, &langs, &mut by_test);
    let index = tests
        .iter()
        .enumerate()
        .map(|(i, t)| ((t.file.clone(), t.line, t.name.clone()), i))
        .collect();
    Matches {
        by_test,
        why,
        index,
    }
}

fn all_results(obs: &ObservedTests) -> Vec<Seen<'_>> {
    let mut out = Vec::new();
    // Results that say where they are, and are in the lists of names too.
    let mut placed: HashMap<(&str, &str), usize> = HashMap::new();
    for r in &obs.located {
        *placed.entry((&r.name, &r.outcome)).or_default() += r.times.max(1) as usize;
    }
    for (list, outcome, word) in [
        (&obs.passed, Outcome::Passed, "passed"),
        (&obs.failed, Outcome::Failed, "failed"),
        (&obs.ignored, Outcome::Ignored, "ignored"),
    ] {
        let mut times: BTreeMap<&str, usize> = BTreeMap::new();
        for n in list {
            *times.entry(n).or_default() += 1;
        }
        let left = times.into_iter().filter_map(|(name, n)| {
            let with_place = placed.get(&(name, word)).copied().unwrap_or(0);
            (n > with_place).then(|| (name, n - with_place))
        });
        out.extend(left.map(|(name, times)| {
            // `tests/test_a.py::TestX::test_b[1]` names its file.
            let (file, name) = pytest_id(name).unwrap_or(("", name));
            Seen {
                name,
                file,
                within: &[],
                suites: &[],
                line: None,
                outcome,
                times,
            }
        }));
    }
    out.extend(obs.located.iter().map(|r: &LocatedResult| Seen {
        name: &r.name,
        file: &r.file,
        within: &r.within,
        suites: &r.suites,
        line: r.line,
        outcome: match r.outcome.as_str() {
            "passed" => Outcome::Passed,
            "failed" => Outcome::Failed,
            _ => Outcome::Ignored,
        },
        times: r.times.max(1) as usize,
    }));
    out
}

/// The file and the rest of a pytest id.
fn pytest_id(name: &str) -> Option<(&str, &str)> {
    let (file, rest) = name.split_once("::")?;
    file.ends_with(".py").then_some((file, rest))
}

/// The results that belong to one test alone.
#[derive(Default, Clone)]
struct Own {
    sure: Vec<usize>,
    /// Those that something speaks against (see [`weak`]), and what.
    weak: Vec<usize>,
    against: Option<&'static str>,
    /// Skipped subtests of it, in an output that does not list those that
    /// ran.
    subtests: Vec<usize>,
}

impl Own {
    fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.weak.is_empty()
    }

    /// A test passes when it did, or a case of it, and nothing of it
    /// failed. The pass of a test whose subtests were all skipped counts
    /// when it asserts something `itself`.
    fn says(
        &self,
        seen: &[Seen<'_>],
        hollow: &[bool],
        itself: impl Fn() -> bool,
    ) -> (Observation, Option<&'static str>) {
        let any = |rs: &[usize], o: Outcome| rs.iter().any(|&r| seen[r].outcome == o);
        let (subs, whole): (Vec<usize>, Vec<usize>) =
            self.sure.iter().partition(|&&r| is_subtest(&seen[r]));
        if any(&self.sure, Outcome::Failed) {
            return (Observation::Failed, None);
        }
        if any(&whole, Outcome::Passed) {
            let solid = whole
                .iter()
                .any(|&r| seen[r].outcome == Outcome::Passed && !hollow[r]);
            let ran = any(&subs, Outcome::Passed);
            let known = subs.iter().any(|&r| !is_unknown_subtest(&seen[r]));
            return if solid && (ran || (subs.is_empty() && self.subtests.is_empty())) || itself() {
                (Observation::Passed, None)
            } else if !solid || known {
                (Observation::Ignored, Some(SUBTESTS_SKIPPED))
            } else {
                (Observation::Ambiguous, Some(SUBTESTS_UNKNOWN))
            };
        }
        if any(&whole, Outcome::Ignored) {
            return (Observation::Ignored, None);
        }
        if any(&self.weak, Outcome::Failed) {
            (Observation::Failed, None)
        } else if any(&self.weak, Outcome::Passed) {
            (Observation::Ambiguous, self.against)
        } else if any(&self.weak, Outcome::Ignored) {
            (Observation::Ignored, None)
        } else {
            (Observation::NotObserved, None)
        }
    }
}

/// A subtest as [`crate::observed`] names pytest's: `test_a[subtest x]`.
fn is_subtest(r: &Seen<'_>) -> bool {
    r.name.ends_with(']') && (r.name.contains("[subtest ") || is_unknown_subtest(r))
}

/// A skip that some subtest of the test may have had.
fn is_unknown_subtest(r: &Seen<'_>) -> bool {
    r.name.ends_with("[subtest?]")
}

/// pytest's summary gives a skipped subtest by its line, without the test.
/// One that a helper skipped can be of any test with subtests.
fn skipped_subtests(
    root: Option<&Path>,
    seen: &[Seen<'_>],
    tests: &[TestCase],
    langs: &[Option<Language>],
    rooted: Rooted,
    tree: &Tree<'_>,
    own: &mut [Own],
) {
    for (r, line) in (0..seen.len()).filter_map(|r| {
        let line = seen[r].line.filter(|_| is_subtest(&seen[r]))?;
        Some((r, line))
    }) {
        let mut placed = false;
        for (i, t) in tests.iter().enumerate() {
            if langs[i] == Some(Language::Python)
                && (t.line..=t.end_line).contains(&line)
                && file_fit(seen[r].file, &t.file, rooted, tree) > 0
            {
                own[i].subtests.push(r);
                placed = true;
            }
        }
        if !placed {
            for (i, t) in tests.iter().enumerate() {
                if langs[i] == Some(Language::Python) && places::has_subtests(root, t) {
                    own[i].subtests.push(r);
                }
            }
        }
    }
}

/// Which passes are of a test whose every subtest was skipped: Go's
/// `TestA/b` below `TestA`, and node's `b` within `a`.
fn hollow_passes(seen: &[Seen<'_>]) -> Vec<bool> {
    const SEP: char = '\u{1f}';
    let path = |r: &Seen<'_>| {
        let mut out = r.file.to_string();
        for w in r.within {
            out.push(SEP);
            out.push_str(w);
        }
        out.push(SEP);
        let go = r.name.split_once('/').is_some_and(|(head, _)| {
            ["Test", "Fuzz", "Example"]
                .iter()
                .any(|p| head.starts_with(p))
                && head.chars().all(|c| c.is_alphanumeric() || c == '_')
        });
        if go {
            out.extend(r.name.chars().map(|c| if c == '/' { SEP } else { c }));
        } else {
            out.push_str(r.name);
        }
        out
    };
    let paths: Vec<String> = seen.iter().map(path).collect();
    let above = |p: &str| -> Vec<usize> { p.match_indices(SEP).map(|(i, _)| i).collect() };
    let mut has: BTreeSet<&str> = BTreeSet::new();
    for p in &paths {
        has.extend(above(p).into_iter().map(|i| &p[..i]));
    }
    let mut live: BTreeSet<&str> = BTreeSet::new();
    for (r, p) in seen.iter().zip(&paths) {
        if r.outcome != Outcome::Ignored && !has.contains(p.as_str()) {
            live.extend(above(p).into_iter().map(|i| &p[..i]));
        }
    }
    paths
        .iter()
        .map(|p| has.contains(p.as_str()) && !live.contains(p.as_str()))
        .collect()
}

/// Results that fit several tests equally: which of them ran is not known,
/// unless one build has them all and nothing else happened. `None` when they
/// say nothing about the others.
fn of_several(
    members: &[usize],
    rs: &[usize],
    seen: &[Seen<'_>],
    tests: &[TestCase],
    tree: &Tree<'_>,
) -> Option<Observation> {
    let all = |o: Outcome| rs.iter().all(|&r| seen[r].outcome == o);
    if all(Outcome::Ignored) {
        // The source says that some of them are skipped: those account for
        // as many.
        let ignored: usize = rs.iter().map(|&r| seen[r].times).sum();
        let skipped = members.iter().filter(|&&t| tests[t].skipped).count();
        return (ignored > skipped).then_some(Observation::Ignored);
    }
    if all(Outcome::Failed) {
        return Some(Observation::Failed);
    }
    if all(Outcome::Passed) && tree.in_one_build(members, tests) {
        return Some(Observation::Passed);
    }
    Some(Observation::Ambiguous)
}

/// Gradle reports a case of a `@ParameterizedTest` as `[1] 5, 10`, with its
/// class and not its method. The first case of each is there when all ran.
fn unnamed_invocations(
    seen: &[Seen<'_>],
    tests: &[TestCase],
    langs: &[Option<Language>],
    by_test: &mut [Observation],
) {
    let mut classes: BTreeMap<(&str, &[String]), Vec<usize>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        if t.kind == TestKind::Parameterised
            && !t.skipped
            && matches!(langs[i], Some(Language::Java | Language::Kotlin))
            && by_test[i] == Observation::NotObserved
        {
            classes.entry((&t.file, &t.scope)).or_default().push(i);
        }
    }
    for ((file, scope), members) in classes {
        let cases: Vec<&Seen<'_>> = seen
            .iter()
            .filter(|r| {
                r.name.starts_with('[')
                    && r.name
                        .split_once(']')
                        .is_some_and(|(n, _)| n[1..].parse::<u32>().is_ok())
                    && class_fit(&class_parts(r.within), scope, file) > INHERITED
            })
            .collect();
        if cases.is_empty() {
            continue;
        }
        let first: usize = cases
            .iter()
            .filter(|r| r.name.starts_with("[1]") && r.outcome == Outcome::Passed)
            .map(|r| r.times)
            .sum();
        let said = if cases.iter().any(|r| r.outcome == Outcome::Failed) {
            Observation::Failed
        } else if first >= members.len() {
            Observation::Passed
        } else {
            Observation::Ambiguous
        };
        for t in members {
            by_test[t] = said;
        }
    }
}

/// The names a test may have for a result called `name`: all of it, or what
/// is left when its suite, module or class comes first and its parameters
/// last.
fn keys(name: &str) -> BTreeSet<String> {
    let whole = squeeze(name);
    let mut out = BTreeSet::new();
    let mut add = |s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            out.insert(s.to_string());
        }
    };
    let mut forms = vec![whole.as_str()];
    forms.extend(whole.strip_suffix("()"));
    // `test_x[a b]`, `param(int)[1]`, `Adds(x: 1)`, `adds()`.
    for cut in ['[', '('] {
        if let Some(i) = whole.find(cut).filter(|&i| i > 0) {
            forms.push(&whole[..i]);
        }
    }
    for form in forms {
        add(form);
        for (i, c) in form.char_indices() {
            if matches!(c, ' ' | ':' | '.' | '/' | '#') {
                add(&form[i + c.len_utf8()..]);
            }
            // `tests::adds::case_1` (rstest), `TestAdd/zero` (Go).
            if matches!(c, ':' | '/') {
                let head = &form[..i];
                add(head.rsplit([':', '/']).next().unwrap_or(head));
                add(head);
            }
        }
    }
    // Minitest's `it` blocks: `test_0001_adds two numbers`.
    if let Some(rest) = whole.strip_prefix("test_")
        && let Some((n, title)) = rest.split_once('_')
        && n.len() == 4
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        add(title);
    }
    // Rails: `test "charge doubles"` is the method `test_charge_doubles`.
    if let Some(title) = whole.strip_prefix("test_") {
        add(&title.replace('_', " "));
    }
    out
}

/// White space as one space, as XML attributes and reporters write it.
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The fixed parts of a title with placeholders (`adds %i and $b`,
/// `` `adds ${n}` ``, `"adds #{n}"`), `None` when it has none or too little
/// text to tell it by.
fn title_pattern(t: &TestCase) -> Option<Vec<String>> {
    pattern_of(&squeeze(&t.name))
}

fn pattern_of(name: &str) -> Option<Vec<String>> {
    let mut parts = vec![String::new()];
    let mut held = false;
    let mut rest = name;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let len = match c {
            '$' | '#' if after.starts_with('{') => after.find('}').map(|i| i + 2),
            '$' if after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => Some(
                1 + after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "_.#".contains(c)))
                    .unwrap_or(after.len()),
            ),
            '%' if after.starts_with(['s', 'd', 'i', 'f', 'j', 'o', 'p', '#', '$', 'c']) => Some(2),
            _ => None,
        };
        match len {
            Some(n) => {
                held = true;
                parts.push(String::new());
                rest = &rest[n..];
            }
            None => {
                parts.last_mut().expect("never empty").push(c);
                // `%%` is a per cent sign.
                rest = after
                    .strip_prefix('%')
                    .filter(|_| c == '%')
                    .unwrap_or(after);
            }
        }
    }
    let text = parts
        .iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .count();
    (held && text >= 3).then_some(parts)
}

/// Whether `name` has the fixed parts in order, ending in the last one. A
/// suite's title may come first.
fn fits_pattern(name: &str, parts: &[String]) -> bool {
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return false;
    };
    let starts = name.starts_with(first.as_str()) || name.contains(&format!(" {first}"));
    let mut at = 0;
    for p in parts {
        let Some(i) = name[at..].find(p.as_str()) else {
            return false;
        };
        at += i + p.len();
    }
    starts && name.ends_with(last.as_str())
}

/// The candidates that `r` fits best, and what speaks against that fit.
fn best(
    r: &Seen<'_>,
    candidates: &BTreeSet<usize>,
    tests: &[TestCase],
    langs: &[Option<Language>],
    rooted: Rooted,
    tree: &Tree<'_>,
) -> (BTreeSet<usize>, Option<&'static str>) {
    let js = std::cell::OnceCell::new();
    let mut top = 0;
    let mut out = BTreeSet::new();
    for &i in candidates {
        let s = match langs[i] {
            Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
                let r = js.get_or_init(|| JsResult::new(r));
                fit_js(r, &tests[i], &tree.scripts[i], rooted, tree)
            }
            Some(Language::Rust) => fit_rust(r, &tests[i], &tree.crates[i], tree),
            lang => fit(r, &tests[i], lang, rooted, tree),
        };
        if s == 0 || s < top || (s == INHERITED && !tree.inherits(r, &tests[i])) {
            continue;
        }
        if s > top {
            top = s;
            out.clear();
        }
        out.insert(i);
    }
    if out.len() > 1 && out.iter().all(|&i| langs[i] == Some(Language::Go)) {
        tree.leave_out_unbuilt(&mut out, tests);
    }
    let mut against = weak(top);
    if against == Some(OTHER_SUITE) && top >= 100 {
        // The result names the file: only another test there can have it.
        let file = out.first().map(|&i| &tests[i].file);
        let there = candidates
            .iter()
            .filter(|&&i| Some(&tests[i].file) == file)
            .count();
        against = against.filter(|_| there > 1);
    }
    (out, against)
}

/// The name fits, and the suites that the result is in are not the test's.
const WEAK: u32 = 2;

/// The name fits, and a test of another file may have the same one.
const WEAK_TITLE: u32 = 3;

/// What speaks against a fit of this score.
fn weak(score: u32) -> Option<&'static str> {
    match score % 100 {
        WEAK => Some(OTHER_SUITE),
        WEAK_TITLE => Some(OTHER_FILE),
        _ => None,
    }
}

/// A method that a class in another place may have inherited.
const INHERITED: u32 = 1;

/// A class that a source file declares.
struct Class {
    file: String,
    /// Its package, or a Python file's module: what comes before its name.
    package: Vec<String>,
    /// The classes it extends.
    bases: Vec<String>,
}

/// The project's classes by name.
type Classes = HashMap<String, Vec<Class>>;

/// What the project's files say about where results are from.
struct Tree<'a> {
    root: Option<&'a Path>,
    /// Paths in results that name a file which has no test in the list.
    elsewhere: BTreeSet<String>,
    /// Go modules, and the directory of each.
    modules: Vec<(String, String)>,
    go: places::GoRun,
    cargo: places::Cargo,
    classes: std::cell::OnceCell<Classes>,
    /// Titles that tests of JavaScript files can have.
    titles: std::cell::OnceCell<places::Titles>,
    own: BTreeSet<&'a str>,
    /// What the results are compared with, for each test in the list.
    scripts: Vec<Script>,
    crates: Vec<places::Crate>,
    /// Every result says exactly which suites it is in.
    exact_suites: bool,
}

impl<'a> Tree<'a> {
    fn new(
        root: Option<&'a Path>,
        command: Option<&str>,
        obs: &ObservedTests,
        seen: &[Seen<'_>],
        tests: &'a [TestCase],
        langs: &[Option<Language>],
    ) -> Self {
        let own: BTreeSet<&str> = tests.iter().map(|t| t.file.as_str()).collect();
        let mut elsewhere = BTreeSet::new();
        if let Some(root) = root {
            let mut look = |path: String| {
                if !path.is_empty()
                    && !Path::new(&path).is_absolute()
                    && !own.contains(path.as_str())
                    && !elsewhere.contains(&path)
                    && root.join(&path).is_file()
                {
                    elsewhere.insert(path);
                }
            };
            let places: BTreeSet<(&str, &[String], &[String])> =
                seen.iter().map(|r| (r.file, r.within, r.suites)).collect();
            for (file, within, suites) in places {
                look(parts(file).join("/"));
                for w in within.iter().chain(suites) {
                    if is_js_file(w) {
                        look(parts(w).join("/"));
                    }
                }
                if let Some(class) = within.first().filter(|c| c.contains('.')) {
                    let p: Vec<&str> = class.split('.').collect();
                    (1..=p.len()).for_each(|n| look(format!("{}.py", p[..n].join("/"))));
                }
            }
        }
        let go = langs.contains(&Some(Language::Go));
        let rust = langs.contains(&Some(Language::Rust));
        let cargo = root
            .filter(|_| rust)
            .map(places::Cargo::new)
            .unwrap_or_default();
        let mut files: HashMap<&str, std::rc::Rc<places::ScriptFile>> = HashMap::new();
        let mut crates: HashMap<&str, places::Crate> = HashMap::new();
        let scripts = tests
            .iter()
            .zip(langs)
            .map(|(t, lang)| match lang {
                Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
                    let file = files
                        .entry(&t.file)
                        .or_insert_with(|| places::ScriptFile::new(root, &t.file).into());
                    Script::new(t, file.clone())
                }
                _ => Script::default(),
            })
            .collect();
        let crates = tests
            .iter()
            .zip(langs)
            .map(|(t, lang)| match lang {
                Some(Language::Rust) => crates
                    .entry(&t.file)
                    .or_insert_with(|| cargo.places(&t.file, rust_paths(&t.file)))
                    .clone(),
                _ => places::Crate::default(),
            })
            .collect();
        Self {
            root,
            elsewhere,
            modules: if go {
                crate::observed::go_modules(root)
            } else {
                Vec::new()
            },
            go: places::GoRun::new(command),
            cargo,
            classes: std::cell::OnceCell::new(),
            titles: std::cell::OnceCell::new(),
            own,
            scripts,
            crates,
            exact_suites: obs.formats == ["tap"],
        }
    }

    /// Of Go tests with one name in one package, leaves out those that the
    /// build does not have: a file for another system, or one whose tag is
    /// not set.
    fn leave_out_unbuilt(&self, members: &mut BTreeSet<usize>, tests: &[TestCase]) {
        let Some(root) = self.root else { return };
        let dir = |i: usize| {
            let mut p = parts(&tests[i].file);
            p.pop();
            p
        };
        let first = members.first().map(|&i| dir(i));
        if !members.iter().all(|&i| Some(dir(i)) == first) {
            return;
        }
        let built: Vec<(usize, Option<bool>, String)> = members
            .iter()
            .map(|&i| {
                let (built, package) = self.go.builds(root, &tests[i].file);
                (i, built, package)
            })
            .collect();
        // Two in one package would not compile.
        let sure: BTreeSet<&str> = built
            .iter()
            .filter(|(_, b, _)| *b == Some(true))
            .map(|(_, _, p)| p.as_str())
            .collect();
        let kept: BTreeSet<usize> = built
            .iter()
            .filter(|(_, b, p)| *b == Some(true) || (b.is_none() && !sure.contains(p.as_str())))
            .map(|(i, _, _)| *i)
            .collect();
        if !kept.is_empty() {
            *members = kept;
        }
    }

    /// Whether one build has every one of these Go tests: `package a` and
    /// `package a_test` in a directory are linked into one binary.
    fn in_one_build(&self, members: &[usize], tests: &[TestCase]) -> bool {
        let Some(root) = self.root else { return false };
        let mut packages = BTreeSet::new();
        members.iter().all(|&i| {
            tests[i].file.ends_with(".go") && {
                let (built, package) = self.go.builds(root, &tests[i].file);
                built == Some(true) && packages.insert(package)
            }
        })
    }

    fn is_class(&self, name: &str) -> bool {
        self.root.is_some_and(|root| {
            self.classes
                .get_or_init(|| classes_of(root))
                .contains_key(name)
        })
    }

    /// Whether a JavaScript file without a test in the list has a test with
    /// this title in these suites, or one other than `file` can have made it
    /// up.
    fn has_title_elsewhere(&self, title: &str, suites: &[&str], file: &str) -> bool {
        self.root.is_some_and(|root| {
            self.titles
                .get_or_init(|| places::Titles::new(root, &self.own))
                .may_be_elsewhere(root, title, suites, file)
        })
    }

    /// Whether the result names a file that has no test in the list.
    fn is_elsewhere(&self, path: &str) -> bool {
        !self.elsewhere.is_empty() && self.elsewhere.contains(&parts(path).join("/"))
    }

    /// The package of a directory: its module's name and what comes after.
    fn package_of(&self, dir: &[&str]) -> Option<String> {
        self.modules
            .iter()
            .filter(|(_, d)| dir.starts_with(&parts(d)))
            .max_by_key(|(_, d)| d.len())
            .map(|(m, d)| {
                let rest = &dir[parts(d).len()..];
                [&[m.as_str()][..], rest].concat().join("/")
            })
    }

    /// Whether the class that `r` names can have `t` from the class it is
    /// declared in. What cannot be told, as for a class that no file
    /// declares, is taken for one that has, unless its full name is given.
    fn inherits(&self, r: &Seen<'_>, t: &TestCase) -> bool {
        let Some(root) = self.root else { return true };
        let Some(base) = t.scope.last() else {
            return true;
        };
        let mut said = class_parts(r.within);
        let mut names: Vec<&str> = r.name.split("::").collect();
        names.pop();
        let by_file = !names.is_empty();
        if by_file {
            said = names;
        }
        let Some((&heir, package)) = said.split_last() else {
            return true;
        };
        // The class around the test's own one.
        if heir != base && t.scope.windows(said.len()).any(|w| w == said) {
            return true;
        }
        let classes = self.classes.get_or_init(|| classes_of(root));
        let mut open: Vec<(&str, bool)> = vec![(heir, true)];
        let mut done = BTreeSet::new();
        while let Some((name, first)) = open.pop() {
            let Some(all) = classes.get(name) else {
                if first {
                    let compiled = [".java", ".kt", ".cs"].iter().any(|e| t.file.ends_with(e));
                    return !compiled || package.is_empty();
                }
                continue;
            };
            if !done.insert(name) {
                continue;
            }
            // Of several with the name, the one in the file or the package
            // it names.
            let here: Vec<_> = all
                .iter()
                .filter(|c| {
                    if !first {
                        false
                    } else if !r.file.is_empty() {
                        parts(&c.file).ends_with(&parts(r.file))
                    } else {
                        !by_file
                            && !package.is_empty()
                            && (c.package.ends_with(&owned(package))
                                || package.ends_with(&borrowed(&c.package)))
                            && !c.package.is_empty()
                    }
                })
                .collect();
            let of = if here.is_empty() {
                all.iter().collect()
            } else {
                here
            };
            for b in of.iter().flat_map(|c| &c.bases) {
                if b == base {
                    return true;
                }
                open.push((b, false));
            }
        }
        false
    }
}

fn owned(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| s.to_string()).collect()
}

fn borrowed(p: &[String]) -> Vec<&str> {
    p.iter().map(String::as_str).collect()
}

/// Reads the class declarations of the project's sources, as far as names
/// go: `class A(B)`, `class A extends B implements C`, `class A : B`,
/// `class A < B`. A Python import under another name counts as a class that
/// extends the first, and what a Ruby file includes as a base of its classes.
fn classes_of(root: &Path) -> Classes {
    use std::sync::LazyLock;
    let pattern = |p: &str| regex::Regex::new(p).expect("a valid pattern");
    static CLASS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?m)\b(?:class|interface|record)\s+(\w+)([^{};]*?)(?:\{|;|:[ \t]*(?:#.*)?\r?$|\r?\n[ \t]*\r?\n)")
            .expect("a valid pattern")
    });
    let renamed = pattern(r"\b(\w+)\s+as\s+(\w+)");
    let package = pattern(r"(?m)^\s*package\s+([\w.`]+)");
    let ruby = pattern(r"(?m)^\s*(?:class|module)\s+(?:\w+::)*(\w+)(?:\s*<\s*([\w:]+))?");
    let included = pattern(r"(?m)^\s*(?:include|extend|prepend)\s+([\w:]+)");
    let mut out = Classes::new();
    let wanted = |p: &Path| {
        matches!(
            Language::from_path(p),
            Some(
                Language::Python
                    | Language::Java
                    | Language::Kotlin
                    | Language::CSharp
                    | Language::Ruby
            )
        )
    };
    for rel in places::files(root, wanted) {
        let Ok(text) = crate::confined::read_confined(root, &root.join(&rel), 1 << 20) else {
            continue;
        };
        let text = String::from_utf8_lossy(&text);
        let lang = Language::from_path(Path::new(&rel));
        let place: Vec<String> = match lang {
            Some(Language::Java | Language::Kotlin) => package
                .captures(&text)
                .map(|c| {
                    c[1].split('.')
                        .map(|p| p.trim_matches('`').to_string())
                        .collect()
                })
                .unwrap_or_default(),
            Some(Language::Python) => owned(&parts(rel.strip_suffix(".py").unwrap_or(&rel))),
            _ => Vec::new(),
        };
        let mut add = |name: &str, bases: Vec<String>| {
            out.entry(name.to_string()).or_default().push(Class {
                file: rel.clone(),
                package: place.clone(),
                bases,
            });
        };
        let last = |s: &str| s.rsplit("::").next().unwrap_or(s).to_string();
        if lang == Some(Language::Ruby) {
            let shared: Vec<String> = included.captures_iter(&text).map(|c| last(&c[1])).collect();
            for c in ruby.captures_iter(&text) {
                let base = c.get(2).map(|b| last(b.as_str()));
                add(&c[1], base.into_iter().chain(shared.clone()).collect());
            }
            continue;
        }
        let heads: Vec<(&str, &str)> = if lang == Some(Language::Kotlin) {
            places::kotlin_classes(&text)
        } else {
            let all = CLASS.captures_iter(&text);
            all.map(|c| c.extract::<2>().1)
                .map(|[name, head]| (name, head))
                .collect()
        };
        for (name, head) in heads {
            let bases = head
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty() && !matches!(*w, "extends" | "implements"))
                .map(str::to_string)
                .collect();
            add(name, bases);
        }
        if lang == Some(Language::Python) {
            for c in renamed.captures_iter(&text) {
                add(&c[2], vec![c[1].to_string()]);
            }
        }
    }
    out
}

fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
}

/// How well a reported path names `file`: 0 when it names another file.
fn file_fit(reported: &str, file: &str, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    if rooted != Rooted::No && tree.is_elsewhere(reported) {
        return 0;
    }
    path_fit(&parts(reported), &parts(file), rooted)
}

fn path_fit(r: &[&str], f: &[&str], rooted: Rooted) -> u32 {
    if r.is_empty() || f.is_empty() {
        return 0;
    }
    if r == f {
        // From a subdirectory the same path is of another file.
        return if rooted == Rooted::No { 90 } else { 95 };
    }
    if r.ends_with(f) {
        return 50 + f.len().min(40) as u32;
    }
    if f.ends_with(r) {
        return match rooted {
            Rooted::Yes => 40,
            Rooted::No | Rooted::Unknown => 95,
        };
    }
    0
}

/// Relative paths that name a file of a test exactly, and no other one by
/// its end, say that the run started at the root; and the reverse.
fn rooted(seen: &[Seen<'_>], tests: &[TestCase], tree: &Tree<'_>) -> Rooted {
    let mut files: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for t in tests {
        let name = t.file.rsplit('/').next().unwrap_or(&t.file);
        files.entry(name).or_default().insert(&t.file);
    }
    let (mut exact, mut suffix) = (false, false);
    for path in seen
        .iter()
        .map(|r| r.file)
        .filter(|f| !f.is_empty() && !f.starts_with('/') && !f.ends_with(".rs"))
        .collect::<BTreeSet<_>>()
    {
        let r = parts(path);
        let Some(same) = r.last().and_then(|n| files.get(n)) else {
            continue;
        };
        let is = same.iter().any(|f| parts(f) == r) || tree.is_elsewhere(path);
        let ends = same
            .iter()
            .any(|f| parts(f) != r && parts(f).ends_with(&r[..]));
        exact |= is && !ends;
        suffix |= ends && !is;
    }
    match (exact, suffix) {
        (true, false) => Rooted::Yes,
        (false, true) => Rooted::No,
        _ => Rooted::Unknown,
    }
}

fn class_parts(within: &[String]) -> Vec<&str> {
    within
        .iter()
        .flat_map(|w| w.split(['.', '$', '+', '/', '\\', ':']))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// How well a reported class names the one a test is in.
fn class_fit(class: &[&str], scope: &[String], file: &str) -> u32 {
    if class.is_empty() {
        return 10;
    }
    let scope: Vec<&str> = scope.iter().map(String::as_str).collect();
    if scope.is_empty() {
        return INHERITED;
    }
    if class == scope {
        return 40;
    }
    let common = scope
        .iter()
        .rev()
        .zip(class.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let said = &class[..class.len() - common];
    let own = &scope[..scope.len() - common];
    let near = 15 + common.min(10) as u32;
    if common == 0 {
        // Kotlin's functions outside a class: `com.shop.PayTestKt`.
        let stem = parts(file).pop().and_then(|n| n.strip_suffix(".kt"));
        let facade = stem.is_some_and(|s| said.last() == Some(&format!("{s}Kt").as_str()));
        return if facade && said[..said.len() - 1] == scope {
            40
        } else {
            INHERITED
        };
    }
    if said.is_empty() || (own.len() > said.len() && own.starts_with(said)) {
        // The class alone, or without the one around it.
        return near;
    }
    // Where the source declares no package, its directory may tell.
    let dirs = parts(file);
    if own.is_empty() && dirs[..dirs.len().saturating_sub(1)].ends_with(said) {
        return 35;
    }
    if own.is_empty() && common > 1 {
        return near;
    }
    // The class of that name in another package.
    INHERITED
}

/// How well result `r` fits test `t`: 0 when it is about another one.
fn fit(r: &Seen<'_>, t: &TestCase, lang: Option<Language>, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    match lang {
        Some(Language::Python) => fit_python(r, t, rooted, tree),
        Some(Language::Go) => fit_go(r, t, tree),
        Some(Language::Java | Language::Kotlin | Language::CSharp) => fit_class(r, t, rooted, tree),
        Some(Language::Ruby) => fit_ruby(r, t, rooted, tree),
        _ => u32::from(squeeze(r.name) == squeeze(&t.name)),
    }
}

/// The file part of a score and the rest: files weigh more than names.
fn with_file(file: u32, rest: u32) -> u32 {
    if rest == 0 { 0 } else { file * 100 + rest }
}

fn fit_python(r: &Seen<'_>, t: &TestCase, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    let id = r.name.trim();
    // Parameters may hold anything, `::` included.
    let bare = match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    };
    let mut names: Vec<&str> = bare.split("::").collect();
    let last = names.pop().unwrap_or_default();
    // `TestX.test_y` (absl), and a display of the whole name.
    let last = last.rsplit('.').next().unwrap_or(last).trim();
    if last != t.name {
        return 0;
    }
    let scope: Vec<&str> = t.scope.iter().map(String::as_str).collect();
    // A method may run in a class that inherits it.
    let class = |said: &[&str]| match (said.is_empty(), scope.is_empty()) {
        _ if said == scope => 20,
        (false, false) => INHERITED,
        _ => 0,
    };
    if !r.file.is_empty() {
        let by_class = if names.is_empty() && !r.within.is_empty() {
            let c = class_parts(r.within);
            let n = scope.len().min(c.len());
            if c[c.len() - n..] == scope[..] {
                20
            } else {
                INHERITED
            }
        } else {
            class(&names)
        };
        return match file_fit(r.file, &t.file, rooted, tree) {
            0 if by_class == INHERITED => INHERITED,
            0 => 0,
            f => with_file(f, by_class),
        };
    }
    if r.within.is_empty() {
        return if names.is_empty() { 10 } else { class(&names) };
    }
    // JUnit XML: `tests.test_m.TestA`, the file and the class in one.
    let said = class_parts(r.within);
    let module = t.file.strip_suffix(".py").unwrap_or(&t.file);
    let mut own = parts(module);
    if own.last() == Some(&"__init__") {
        own.pop();
    }
    own.extend(&scope);
    // A directory's own dots (`v1.2`) are not told from the others.
    let own: Vec<&str> = own.iter().flat_map(|p| p.split('.')).collect();
    let said_file = (1..=said.len()).any(|n| {
        let path = format!("{}.py", said[..n].join("/"));
        tree.is_elsewhere(&path)
    });
    if said_file && rooted != Rooted::No {
        return if scope.is_empty() { 0 } else { INHERITED };
    }
    match path_fit(&said, &own, rooted) {
        0 if said.first() == Some(&"__main__") && said[1..] == scope => 5,
        0 if !scope.is_empty() => INHERITED,
        0 => 0,
        f => with_file(f, 20),
    }
}

/// A test's module path, given where its crate's root file is.
fn rust_paths(file: &str) -> Vec<(String, String, Vec<String>)> {
    let p = parts(file);
    let mut out = Vec::new();
    for (i, dir) in p.iter().enumerate() {
        if !matches!(*dir, "src" | "tests" | "benches" | "examples") || i + 1 >= p.len() {
            continue;
        }
        let krate = p[..i].last().map_or(String::new(), |s| s.replace('-', "_"));
        let mut rest: Vec<String> = p[i + 1..].iter().map(|s| s.to_string()).collect();
        let last = rest.pop().unwrap_or_default();
        let stem = last.strip_suffix(".rs").unwrap_or(&last).to_string();
        let root = |r: &str| format!("{dir}/{r}");
        if *dir == "src" {
            if rest.first().is_some_and(|b| b == "bin") {
                out.push((
                    krate,
                    root(&format!("bin/{}", p[i + 2..].join("/"))),
                    vec![],
                ));
                continue;
            }
            if rest.is_empty() && matches!(stem.as_str(), "lib" | "main") {
                out.push((krate, root(&last), rest));
                continue;
            }
            if stem != "mod" {
                rest.push(stem);
            }
            out.push((krate, "src/".to_string(), rest));
        } else if rest.is_empty() {
            // A crate of its own, or a module of its siblings.
            out.push((krate.clone(), root(&last), vec![]));
            out.push((krate, format!("{dir}/"), vec![stem]));
        } else {
            // `tests/suite/main.rs` is a crate and `tests/common/mod.rs` a
            // module; `tests/suite/a.rs` is a module of either kind.
            let first = rest.remove(0);
            if rest.is_empty() && stem == "main" {
                out.push((krate, root(&format!("{first}/main.rs")), vec![]));
                continue;
            }
            if stem != "mod" {
                rest.push(stem);
            }
            out.push((
                krate.clone(),
                root(&format!("{first}/main.rs")),
                rest.clone(),
            ));
            rest.insert(0, first);
            out.push((krate, format!("{dir}/"), rest));
        }
    }
    out
}

fn fit_rust(r: &Seen<'_>, t: &TestCase, places: &places::Crate, tree: &Tree<'_>) -> u32 {
    let said: Vec<&str> = r
        .name
        .split("::")
        .map(|s| s.trim().trim_start_matches("r#"))
        .collect();
    let name = t.name.trim_start_matches("r#");
    let mut tail: Vec<&str> = t.scope.iter().map(String::as_str).collect();
    tail.push(name);
    // rstest and test_case add a segment for the case.
    let same = |said: &[&str], own: &[&str]| {
        said == own || (said.len() == own.len() + 1 && said.starts_with(own))
    };
    // JUnit from libtest has the modules apart (`tests` and `works`), and
    // cargo2junit the crate before them.
    let mut whole: Vec<&str> = r.within.iter().flat_map(|w| w.split("::")).collect();
    whole.extend(&said);
    let apart = r.file.is_empty() && !r.within.is_empty();
    let is =
        |own: &[&str]| same(&said, own) || (apart && (same(&whole, own) || same(&whole[1..], own)));
    let krate = r
        .within
        .first()
        .map(|c| c.split("::").next().unwrap_or(c).replace('-', "_"));
    // Cargo's `Running` line names a crate; a results file may name a module
    // in its place.
    let sure = !r.file.is_empty() || krate.as_deref().is_some_and(|k| tree.cargo.has(k));
    let of_crate = |own: &str, root: &str, names: Option<&BTreeSet<String>>| match (&krate, names) {
        (None, _) => Some(false),
        (Some(k), Some(names)) => {
            let same = names.contains(k.as_str()) || places::crate_of_root(root) == *k;
            // A module that any binary of the directory can have.
            let any = root.ends_with('/') && root != "src/";
            (same || !sure || any).then_some(same)
        }
        (Some(k), None) => Some(!own.is_empty() && k == own),
    };
    let mut top = 0;
    for places::RootFile {
        krate: own,
        root,
        modules,
        names,
    } in &places.roots
    {
        let mut full: Vec<&str> = modules.iter().map(String::as_str).collect();
        full.extend(&tail);
        if !is(&full) {
            continue;
        }
        let place = if r.file.is_empty() {
            // nextest: `crate::binary`.
            let bin = r.within.first().and_then(|c| c.split_once("::"));
            match bin {
                Some((_, b)) if root.ends_with(&format!("/{b}.rs")) => 30,
                Some((_, b)) if root.ends_with(&format!("/{b}/main.rs")) => 30,
                Some((_, b)) if b.starts_with("bin/") && root == "src/main.rs" => 25,
                None if apart && root == "src/lib.rs" => 25,
                _ => 20,
            }
        } else if r.file == *root
            || (root.ends_with('/')
                && r.file.starts_with(root)
                && !(root == "src/" && r.file.starts_with("src/bin/")))
        {
            30
        } else {
            continue;
        };
        // Two packages may each have the test; their names tell.
        let Some(same) = of_crate(own, root, names.as_ref()) else {
            continue;
        };
        top = top.max(place + if same { 5 } else { 0 });
    }
    if top > 0 {
        return top;
    }
    let root = if r.file.is_empty() { "src/" } else { r.file };
    let names = tree.cargo.crates(places.package, root);
    if of_crate("", root, names.as_ref()).is_none() {
        return 0;
    }
    // A root file or module under a `path` of its own.
    if !r.file.is_empty() && parts(&t.file).ends_with(&parts(r.file)) {
        return if is(&tail) { 25 } else { 0 };
    }
    let n = tail.len();
    let ends = said.ends_with(&tail) || (said.len() > n && said[..said.len() - 1].ends_with(&tail));
    // A file in `tests/` that is its own crate has no module of that name.
    let own_crate = !r.file.is_empty()
        && !r.file.starts_with("src/")
        && (places.roots.iter().take(places.usual)).all(|p| said.len() <= p.modules.len() + n);
    // Only `#[path]` and `include!` give a file another place than its own.
    let moved = tree.root.is_none_or(|root| {
        tree.cargo
            .moved_to(root, &t.file, &said[..said.len() - n.min(said.len())])
    });
    if ends && said.len() > n && !own_crate && moved {
        5
    } else {
        0
    }
}

fn fit_go(r: &Seen<'_>, t: &TestCase, tree: &Tree<'_>) -> u32 {
    let name = r.name.trim();
    let is = |own: &str| name == own || name.strip_prefix(own).is_some_and(|x| x.starts_with('/'));
    let named = if t.reported_as.is_empty() {
        is(&t.name)
    } else {
        t.reported_as.iter().any(|n| is(n))
    };
    if !named {
        return 0;
    }
    let dir = parts(&t.file);
    let dir = &dir[..dir.len().saturating_sub(1)];
    if !r.file.is_empty() {
        // The package's directory, found through its go.mod.
        return if parts(r.file) == dir { 90 } else { 0 };
    }
    let Some(package) = r.within.first() else {
        return 10;
    };
    // By its path, or by the last part of it (go-junit-report before 2).
    if let Some(own) = tree.package_of(dir) {
        if *package == own {
            return 90;
        }
        if !package.contains('/') {
            return if own.rsplit('/').next() == Some(package) {
                50
            } else {
                0
            };
        }
        if crate::observed::package_dir(&tree.modules, package).is_some() {
            return 0;
        }
    }
    let package = parts(package);
    let common = dir
        .iter()
        .rev()
        .zip(package.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if dir.is_empty() {
        15
    } else {
        INHERITED + 10 * common.min(8) as u32
    }
}

fn fit_class(r: &Seen<'_>, t: &TestCase, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    let whole = squeeze(r.name);
    let bare = match whole.find('(') {
        // `adds()`, `param(int)[1]`, `Adds(x: 1)`: no space before it.
        Some(i) if !whole[..i].ends_with(' ') => &whole[..i],
        // MSTest puts one before the data of a row.
        Some(i) if t.kind == TestKind::Parameterised && t.file.ends_with(".cs") => {
            whole[..i].trim_end()
        }
        _ => whole.as_str(),
    };
    let bare = match bare.find('[') {
        Some(i) if whole.ends_with(']') => &bare[..i],
        _ => bare,
    };
    let titled = t
        .titles
        .iter()
        .map(|s| squeeze(s))
        .any(|s| s == whole || (!s.is_empty() && whole.strip_suffix("()") == Some(&s)));
    let own = squeeze(&t.name);
    // Gradle: `charge (sandbox)()`.
    let called = whole.strip_suffix("()") == Some(&own);
    if !titled && !called && bare != own && whole != own {
        return 0;
    }
    let class = class_fit(&class_parts(r.within), &t.scope, &t.file);
    if r.file.is_empty() {
        return class;
    }
    match file_fit(r.file, &t.file, rooted, tree) {
        0 if class == INHERITED => INHERITED,
        0 => 0,
        f => with_file(f, class),
    }
}

fn fit_ruby(r: &Seen<'_>, t: &TestCase, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    let close = |s: &str| s.split_whitespace().collect::<String>();
    let own = close(&t.name);
    let name = close(r.name);
    let mut full: String = t.scope.iter().map(|s| close(s)).collect();
    full.push_str(&own);
    let minitest = r
        .name
        .strip_prefix("test_")
        .and_then(|s| s.get(4..))
        .and_then(|s| s.strip_prefix('_'))
        .is_some_and(|s| close(s) == own);
    let rails = r
        .name
        .strip_prefix("test_")
        .is_some_and(|s| s == squeeze(&t.name).replace(' ', "_"));
    let mut by_name = if name == own || minitest || rails {
        let class = class_parts(r.within);
        match class.last() {
            None => 10,
            Some(c) if t.scope.iter().any(|s| s == c) => 20,
            // Another class has it when it inherits or includes it.
            Some(c) if tree.is_class(c) && r.file.is_empty() => INHERITED,
            Some(_) => 5,
        }
    } else if name == full {
        20
    } else {
        0
    };
    if r.file.is_empty() {
        return by_name;
    }
    let file = file_fit(r.file, &t.file, rooted, tree);
    if file == 0 {
        // An example group shared from another file reports that file.
        return 0;
    }
    if let Some(line) = r.line {
        // The line of the example settles which one it is.
        by_name = if line == t.line {
            40
        } else if (t.line..=t.end_line).contains(&line) && by_name > 0 {
            30
        } else {
            by_name.min(1)
        };
    }
    with_file(file, by_name)
}

pub(crate) fn is_js_file(s: &str) -> bool {
    let ext = s.rsplit('.').next().unwrap_or_default();
    s.contains('.')
        && matches!(
            ext,
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts"
        )
}

/// A result as it is compared with tests in JavaScript.
struct JsResult<'a> {
    file: &'a str,
    name: String,
    suites: bool,
    /// The suites it is in, without those that stand for the whole run.
    said: String,
}

/// Between the names of suites.
const BETWEEN: &str = "\u{1f}";

impl<'a> JsResult<'a> {
    fn new(r: &'a Seen<'_>) -> Self {
        /// Names that reporters give the whole run.
        const WHOLE: &[&str] = &[
            "jest tests",
            "mocha tests",
            "vitest tests",
            "root suite",
            "tests",
            "test",
        ];
        // Vitest puts the file in the class or suite name.
        let around = || r.within.iter().chain(r.suites).map(String::as_str);
        let file = if r.file.is_empty() {
            around().find(|w| is_js_file(w)).unwrap_or_default()
        } else {
            r.file
        };
        let suites: Vec<String> = around().filter(|w| !is_js_file(w)).map(squeeze).collect();
        let said: Vec<&str> = suites
            .iter()
            .map(String::as_str)
            .filter(|s| !WHOLE.contains(&s.to_ascii_lowercase().as_str()))
            .collect();
        Self {
            file,
            name: squeeze(r.name),
            suites: !suites.is_empty(),
            said: said.join(BETWEEN),
        }
    }
}

/// A test in JavaScript as results are compared with it.
#[derive(Default)]
struct Script {
    title: String,
    /// The suites around it, and whether the title of each is computed.
    scope: Vec<(String, bool)>,
    file: std::rc::Rc<places::ScriptFile>,
}

impl Script {
    fn new(t: &TestCase, file: std::rc::Rc<places::ScriptFile>) -> Self {
        // `${a}`, `%s`, `Button.name` and `NAME` are written out in the
        // report.
        let computed = |s: &str| {
            s.contains(['$', '%', '`'])
                || (s.contains('.') && !s.contains(' '))
                || file.names_a_suite(s)
        };
        Self {
            title: squeeze(&t.name),
            scope: t
                .scope
                .iter()
                .map(|s| squeeze(s))
                .map(|s| {
                    let c = computed(&s);
                    (s, c)
                })
                .collect(),
            file,
        }
    }
}

fn fit_js(r: &JsResult<'_>, t: &TestCase, own: &Script, rooted: Rooted, tree: &Tree<'_>) -> u32 {
    let (name, title) = (&r.name, &own.title);
    let joined = |from: usize, sep: &str| {
        let mut p: Vec<&str> = own.scope[from..].iter().map(|(s, _)| s.as_str()).collect();
        p.push(title);
        p.join(sep)
    };
    let seps = [" ", " > ", " › ", " - ", ": ", " / "];
    let by_name = if name == title {
        // The suites it reports, when it does, tell whose it is.
        if !r.suites {
            10
        } else {
            suite_fit(r, own, title, tree.exact_suites)
        }
    } else if !own.scope.is_empty() && seps.iter().any(|s| *name == joined(0, s)) {
        30
    } else if (1..own.scope.len()).any(|i| seps.iter().any(|s| *name == joined(i, s))) {
        if !r.suites {
            15
        } else {
            suite_fit(r, own, name, tree.exact_suites).min(15)
        }
    } else if title_pattern(t).is_some_and(|p| fits_pattern(name, &p))
        || seps
            .iter()
            .any(|s| pattern_of(&joined(0, s)).is_some_and(|p| fits_pattern(name, &p)))
    {
        8
    } else {
        0
    };
    if by_name == 0 {
        return 0;
    }
    if r.file.is_empty() {
        // Those of its suites that the result can be compared with.
        let suites: Vec<&str> = if name == title && !r.suites {
            Vec::new()
        } else {
            own.scope.iter().map(|(s, _)| s.as_str()).collect()
        };
        return if by_name > WEAK_TITLE && tree.has_title_elsewhere(title, &suites, &t.file) {
            WEAK_TITLE
        } else {
            by_name
        };
    }
    match file_fit(r.file, &t.file, rooted, tree) {
        0 => 0,
        f => with_file(f, by_name),
    }
}

/// How well the suites that a result is listed under are those around a
/// test: [`WEAK`] when they are others.
fn suite_fit(r: &JsResult<'_>, own: &Script, title: &str, exact: bool) -> u32 {
    // The parts are found in order, whatever stands between them.
    let mut rest = r.said.as_str();
    let mut other = String::new();
    let mut found = 0u32;
    let mut missing = false;
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    for (s, computed) in &own.scope {
        let at = rest.match_indices(s.as_str()).map(|(i, _)| i).find(|&i| {
            edge(rest[..i].chars().next_back()) && edge(rest[i + s.len()..].chars().next())
        });
        match at {
            Some(i) if !s.is_empty() => {
                other.push_str(&rest[..i]);
                rest = &rest[i + s.len()..];
                found += 1;
            }
            _ if *computed => {
                other.clear();
                rest = "";
            }
            _ => missing = true,
        }
    }
    other.push_str(rest.strip_suffix(title).unwrap_or(rest));
    let is_other = other.chars().any(char::is_alphanumeric);
    match (missing, is_other) {
        // A suite that `describe` has another name for is written in the
        // file, if nowhere else.
        (false, true) if exact && !own.file.has_all(other.split(BETWEEN)) => WEAK,
        (false, _) => 20 + 2 * found.min(10) - u32::from(is_other),
        // A reporter that gives only the innermost one.
        (true, false) => 12,
        (true, true) => WEAK,
    }
}
