//! Which test of the source a runner's result is about.
//!
//! Runners name tests in many ways, and two tests may share a name. Each
//! result is given to the test it fits best, by the file, package, module,
//! class or suite it names: a test that did not run must not take the pass
//! of another one with its name. A result that fits several tests equally
//! credits none of them. Counting does not help: one test has several
//! results when it is run twice, reported twice or called with other
//! arguments.

mod go_build;
mod node_spec;
mod places;
mod rows;
mod skips;
mod subtests;
mod titles;

pub(crate) use go_build::is_for_one_platform;
pub(crate) use skips::{CanSkip, Skipped, of as skipped_of, read as read_skips};

use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::model::{LocatedResult, ObservedTests, TestCase, TestKind};
use crate::observed::Observation;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
    /// The test that it is surely of.
    of: Option<usize>,
    /// Known only by its subtests: it is not listed itself.
    as_suite: bool,
}

/// What each test of the source did, by its place in the list given.
pub struct Matches {
    by_test: Vec<Observation>,
    /// Why a result does not count for a test, where that is known.
    why: BTreeMap<usize, String>,
    /// Tests of which a results file lists only the subtests.
    unsure: BTreeSet<usize>,
    index: HashMap<(String, usize, String), usize>,
    /// Of the requirements that a tag gives to subtests of a test.
    about: subtests::Said,
}

impl Matches {
    /// What `test` did. A test that is not in the list was not observed.
    pub fn of(&self, test: &TestCase) -> Observation {
        self.index
            .get(&(test.file.clone(), test.line, test.name.clone()))
            .map_or(Observation::NotObserved, |&i| self.by_test[i])
    }

    /// What keeps `test` from being credited, beyond [`Matches::of`].
    pub fn why(&self, test: &TestCase) -> Option<&str> {
        let i = self
            .index
            .get(&(test.file.clone(), test.line, test.name.clone()))?;
        self.why.get(i).map(String::as_str)
    }

    /// What `test` did for `spec`: when a tag gives it to a subtest, what
    /// that one did, and what keeps it from being credited.
    pub(crate) fn for_requirement(
        &self,
        test: &TestCase,
        spec: &RequirementSpec,
    ) -> (Observation, Option<String>) {
        let whole = (self.of(test), self.why(test).map(str::to_string));
        if self.about.is_empty() {
            return whole;
        }
        let Some(&i) = self
            .index
            .get(&(test.file.clone(), test.line, test.name.clone()))
        else {
            return whole;
        };
        let unsure = whole.0 == Observation::Ambiguous && self.unsure.contains(&i);
        if whole.0 != Observation::Passed && !unsure {
            return whole;
        }
        let Some(ids) = crate::matcher::only_tags(test, spec) else {
            return whole;
        };
        ids.into_iter()
            .filter_map(|id| self.about.get(&(i, id.to_ascii_lowercase())))
            // That a subtest was skipped is known all the same.
            .filter(|(said, _)| !unsure || *said == Observation::Ignored)
            .min_by_key(|(said, _)| *said == Observation::Ambiguous)
            .map_or(whole, |(said, why)| (*said, Some(why.clone())))
    }
}

/// The requirements that a tag gives to subtests that check nothing, for an
/// output that names no tests: by test and id, and why.
pub(crate) fn unchecked_subtests(
    focuses: &[Focus],
    tests: &[TestCase],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<String> {
    of_requirement(focuses, tests, test, spec).find_map(subtests::unchecked)
}

/// What is not known of the subtests that a tag of a requirement is about:
/// what one of them runs was not found, and no other checks something.
pub(crate) fn unread_subtests(
    focuses: &[Focus],
    tests: &[TestCase],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<String> {
    of_requirement(focuses, tests, test, spec).find_map(subtests::unread)
}

fn of_requirement<'a>(
    focuses: &'a [Focus],
    tests: &'a [TestCase],
    test: &'a TestCase,
    spec: &RequirementSpec,
) -> impl Iterator<Item = &'a Focus> {
    let ids = crate::matcher::only_tags(test, spec).unwrap_or_default();
    focuses.iter().filter(move |f| {
        tests[f.test].line == test.line
            && tests[f.test].file == test.file
            && ids.iter().any(|id| id.eq_ignore_ascii_case(&f.id))
    })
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
const OTHER_CLASS: &str =
    "its result names another class, and nothing shows that it has the test from this one";
const ONLY_AS_SUITE: &str = "the report shows it only as the suite of its subtests, which does not tell whether it was skipped or is marked `todo` itself. Use node's `tap` reporter";
const OTHER_FILE: &str = "its result names no file, and a test of another file can have its title";
const UNNAMED_CASES: &str = "the report calls its cases `[1] …` without the name of the test, and does not have them for each parameterised test of the class. Put `{displayName}` in the name of the cases (`junit.jupiter.params.displayname.default`)";

/// [`match_results_in`] for results of `command`, which says how Go files
/// with build constraints were built.
pub fn match_results_of(
    root: Option<&Path>,
    command: Option<&str>,
    obs: &ObservedTests,
    tests: &[TestCase],
) -> Matches {
    match_results_about(root, command, obs, tests, &[])
}

/// [`match_results_of`] with the tags that are about subtests.
pub(crate) fn match_results_about(
    root: Option<&Path>,
    command: Option<&str>,
    obs: &ObservedTests,
    tests: &[TestCase],
    focuses: &[Focus],
) -> Matches {
    match_listed(root, command, obs, tests, focuses, ReadFor::Results)
}

/// What results are read for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadFor {
    /// To see which tests passed.
    Results,
    /// To refuse what was skipped, in a run whose exit code is the evidence.
    /// `whole`: a subtest that is not among them did not run.
    Skips { whole: bool },
}

/// [`match_results_about`], with what the results are read for.
fn match_listed(
    root: Option<&Path>,
    command: Option<&str>,
    obs: &ObservedTests,
    tests: &[TestCase],
    focuses: &[Focus],
    read_for: ReadFor,
) -> Matches {
    let for_skips = read_for != ReadFor::Results;
    let langs: Vec<Option<Language>> = tests
        .iter()
        .map(|t| Language::from_path(Path::new(&t.file)))
        .collect();
    let mut seen = all_results(obs);
    let project = Project::new(root, tests);
    seen.extend(tests_of_subtests(&project, obs, tests, &langs));
    let tree = Tree::new(project, command, obs, &seen, tests, &langs);
    /// From so many tests of one name on, they are looked up by their class.
    const MANY: usize = 16;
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
    let by_class: HashMap<&str, ByClass> = by_name
        .iter()
        .filter(|(_, all)| all.len() > MANY)
        .map(|(name, all)| (name.as_str(), ByClass::new(all, tests, &langs)))
        .collect();
    let fits: Vec<Fit> = seen
        .iter()
        .map(|r| {
            if let Some(t) = r.of {
                return Fit {
                    tests: [t].into(),
                    ..Fit::default()
                };
            }
            let mut candidates: BTreeSet<usize> = BTreeSet::new();
            if is_subtest(r) && r.line.is_some() {
                return Fit::default();
            }
            // Whether some were left out, which are of other classes.
            let mut many = false;
            for key in keys(r.name) {
                let all = by_name.get(&key).map_or(&[][..], Vec::as_slice);
                let near = by_class
                    .get(key.as_str())
                    .and_then(|near| Some((near, tree.declared_class(r)?)));
                if let Some((near, class)) = near {
                    let classes = tree.classes.get_or_init(Classes::default);
                    let above = tree.above(classes, class);
                    if above.len() < all.len() {
                        many = true;
                        candidates.extend(&near.others);
                        for c in above.iter().chain([&hash_of(class)]) {
                            candidates.extend(near.of.get(c).into_iter().flatten());
                        }
                        continue;
                    }
                }
                candidates.extend(all);
            }
            if let Some(line) = r.line {
                candidates.extend(by_line.get(&line).into_iter().flatten());
            }
            if candidates.is_empty() && !many && !patterns.is_empty() {
                let name = squeeze(r.name);
                let fits = |(i, p): &&(usize, Vec<String>)| {
                    // RSpec writes the groups before the title.
                    fits_pattern(&name, p)
                        || (langs[*i] == Some(Language::Ruby)
                            && name.contains(&p[0])
                            && ends(&name).any(|end| fits_pattern(end, p)))
                };
                candidates.extend(patterns.iter().filter(fits).map(|(i, _)| *i));
            }
            let several = many || candidates.len() > 1;
            best(r, &candidates, several, tests, &langs, rooted, &tree)
        })
        .collect();

    let mut own: Vec<Own> = vec![Own::default(); tests.len()];
    let mut shared: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (
        r,
        Fit {
            tests: fit,
            weak,
            heir,
        },
    ) in fits.into_iter().enumerate()
    {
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
            // No evidence that it passed, but no reason to refuse it.
            _ if seen[r].as_suite && !for_skips => {
                for t in fit {
                    own[t].weak.push(r);
                    own[t].against = Some(ONLY_AS_SUITE);
                }
            }
            [t] if weak.is_some() => {
                own[t].weak.push(r);
                own[t].against = weak;
            }
            [t] if heir => own[t].heirs.push(r),
            [t] => own[t].sure.push(r),
            _ => shared.entry(fit).or_default().push(r),
        }
    }
    skipped_subtests(&seen, tests, &langs, rooted, &tree, &mut own);
    for (o, script) in own.iter_mut().zip(&tree.scripts) {
        o.leave_out_other_suites(&seen, script, tree.exact_suites);
    }
    let hollow = hollow_passes(&seen);
    let mut paths: Vec<(String, usize)> = seen.iter().map(subtests::path_of).zip(0..).collect();
    paths.sort_unstable();
    let mut why = BTreeMap::new();
    let mut unsure = BTreeSet::new();
    let mut by_test = Vec::with_capacity(tests.len());
    for (i, o) in own.iter().enumerate() {
        let itself = || {
            places::asserts_itself(&tree.texts, &tests[i], langs[i])
                || for_skips && {
                    // A subtest that passed has some of its own that were
                    // skipped: no evidence, but no reason to refuse it.
                    let ran = subtests::with_subtests(&o.sure, &seen, &paths);
                    places::subtest_asserts_itself(&tree.texts, &tests[i], langs[i], &ran)
                }
        };
        let (said, because) = o.says(&seen, &hollow, &itself);
        by_test.push(said);
        if because == Some(ONLY_AS_SUITE) {
            unsure.insert(i);
        }
        why.extend(because.map(|b| (i, tree.reason(b, &tests[i]))));
    }
    for (members, rs) in &shared {
        let Some(said) = of_several(members, rs, &seen, tests, &tree) else {
            continue;
        };
        for &t in members {
            // One with results of its own needs no others.
            if own[t].is_empty() && !tests[t].skipped {
                let said = match said {
                    Observation::Ambiguous if tree.has_all_passes(t, members, rs, &seen, tests) => {
                        Observation::Passed
                    }
                    _ => said,
                };
                by_test[t] = match by_test[t] {
                    Observation::NotObserved => said,
                    before if before == said => said,
                    _ => Observation::Ambiguous,
                };
            }
        }
    }
    for t in unnamed_invocations(obs, tests, rooted, &tree, &mut by_test) {
        why.entry(t).or_insert_with(|| UNNAMED_CASES.to_string());
    }
    let about = if focuses.is_empty() {
        subtests::Said::new()
    } else {
        // What several tests share is of each of them here.
        for (members, rs) in &shared {
            for &t in members {
                own[t].weak.extend(rs);
            }
        }
        let results = subtests::Results {
            seen: &seen,
            hollow: &hollow,
            paths,
            lists_all: obs.formats.iter().all(|f| f == "go-test" || f == "tap"),
            whole: read_for != ReadFor::Skips { whole: false },
        };
        subtests::judge(focuses, &results, &own, &langs)
    };
    let index = tests
        .iter()
        .enumerate()
        .map(|(i, t)| ((t.file.clone(), t.line, t.name.clone()), i))
        .collect();
    Matches {
        by_test,
        why,
        unsure,
        index,
        about,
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
                of: None,
                as_suite: false,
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
        of: None,
        as_suite: false,
    }));
    out
}

/// node's JUnit report has a test with subtests only as the suite around
/// them. It passed, or the run would have failed, unless it was skipped in
/// the end or is still to be done, which that does not say. A `describe` looks the
/// same, and so does a subtest with subtests of its own: the suite is the
/// test's when those around it are exactly the ones that the test is
/// declared in, no result has its name, no suite of the project can have it,
/// and all in it are subtests that the source of the test names, or the
/// results name the file and the test is the only one there that it can be.
fn tests_of_subtests<'a>(
    project: &Project<'_>,
    obs: &'a ObservedTests,
    tests: &[TestCase],
    langs: &[Option<Language>],
) -> Vec<Seen<'a>> {
    /// The tests of a name in the same suites, and their subtests.
    #[derive(Default)]
    struct Of {
        tests: Vec<usize>,
        subtests: titles::Declared,
    }
    let results = || obs.located.iter().filter(|r| r.within == ["test"]);
    let suites: BTreeSet<&str> = results()
        .flat_map(|r| r.suites.iter().map(String::as_str))
        .collect();
    // By the name of the test, and the suites that it is declared in.
    let mut made: BTreeMap<&str, HashMap<Vec<String>, Of>> = BTreeMap::new();
    let mut of_files: HashMap<&str, titles::FileSubtests> = HashMap::new();
    for (i, (t, l)) in tests.iter().zip(langs).enumerate() {
        if is_script(*l) && suites.contains(t.name.as_str()) {
            let text = project.texts.get(&t.file);
            let scope = t.scope.iter().map(|s| squeeze(s)).collect();
            let at = made.entry(&t.name).or_default().entry(scope).or_default();
            at.tests.push(i);
            // A name of its own can be one of another test, too.
            at.subtests.extend(titles::subtests_in(text.of(t)));
            if let Some(lists) = &project.lists {
                of_files
                    .entry(&t.file)
                    .or_insert_with(|| titles::FileSubtests::new(lists, &t.file, &text.whole))
                    .add_to(&mut at.subtests, t.line, t.end_line.max(t.line));
            }
        }
    }
    if made.is_empty() {
        return Vec::new();
    }
    let lists = [&obs.passed, &obs.failed, &obs.ignored];
    for name in lists
        .into_iter()
        .flatten()
        .chain(obs.located.iter().map(|r| &r.name))
    {
        made.remove(name.as_str());
    }
    made.retain(|name, _| {
        project
            .titles()
            .is_some_and(|t| !t.describes(&squeeze(name)))
    });
    // The one test that a suite in the results of `file` can be, whatever
    // its subtests are called: they can be made by another function.
    let only = |of: &Of, name: &str, file: &str| -> Option<usize> {
        let titles = project.titles()?;
        let name = squeeze(name);
        let file = titles.script(file)?;
        let mut there = of.tests.iter().filter(|&&t| tests[t].file == file);
        match (there.next(), there.next()) {
            (Some(&t), None) => (!titles.is_open(&name, file)).then_some(t),
            // A file that only helps: node names the one that calls `test`.
            (None, _) if !project.own.contains(file) => {
                let [t] = of.tests[..] else { return None };
                let own = tests[t].file.as_str();
                let others = titles.elsewhere(project.root?, &name, &name, &[], own);
                (others.is_none() && !titles.is_open(&name, own)).then_some(t)
            }
            _ => None,
        }
    };
    // By file and path.
    /// Whether all in it can be the test's, and the test.
    type Suite<'a> = (bool, Option<Seen<'a>>);
    let mut out: BTreeMap<(&str, &[String]), Suite<'a>> = BTreeMap::new();
    for r in results() {
        for (i, name) in r.suites.iter().enumerate() {
            let Some(made) = made.get(name.as_str()) else {
                continue;
            };
            let around: Vec<String> = r.suites[..i].iter().map(|s| squeeze(s)).collect();
            let Some(made) = made.get(&around) else {
                continue;
            };
            let of = out.entry((&r.file, &r.suites[..=i])).or_insert_with(|| {
                let only = only(made, name, &r.file);
                let seen = Seen {
                    name,
                    file: &r.file,
                    within: &r.within,
                    suites: &r.suites[..i],
                    line: None,
                    outcome: Outcome::Passed,
                    times: 1,
                    of: only,
                    as_suite: true,
                };
                (only.is_some(), Some(seen))
            });
            let (any, seen) = of;
            let child = || squeeze(r.suites.get(i + 1).unwrap_or(&r.name));
            if !*any && !made.subtests.has(&child()) {
                *seen = None;
            }
        }
    }
    out.into_values().filter_map(|(_, seen)| seen).collect()
}

fn is_script(l: Option<Language>) -> bool {
    matches!(
        l,
        Some(Language::JavaScript | Language::TypeScript | Language::Tsx)
    )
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
    /// Those of a class that has the test from its own.
    heirs: Vec<usize>,
    /// Those that something speaks against (see [`weak`]), and what.
    weak: Vec<usize>,
    against: Option<&'static str>,
    /// Skipped subtests of it, in an output that does not list those that
    /// ran.
    subtests: Vec<usize>,
}

impl Own {
    fn is_empty(&self) -> bool {
        self.sure.is_empty() && self.heirs.is_empty() && self.weak.is_empty()
    }

    /// A test in JavaScript whose suites are all known has its results under
    /// one of them. When it was skipped under one and passed under another,
    /// a call that the source does not explain made one of the two, and
    /// which of them is the test's is not known. Where the results of node
    /// give all that is around each (`exact`, or by their class), one that
    /// was skipped where the test is declared is the test's, and one that
    /// passed elsewhere is another test, or a subtest of its name.
    fn leave_out_other_suites(&mut self, seen: &[Seen<'_>], script: &Script, exact: bool) {
        if self.sure.len() < 2 || script.scope.iter().any(|(_, computed)| *computed) {
            return;
        }
        let any = |here: bool, outcome: Outcome| {
            self.sure.iter().map(|&r| &seen[r]).any(|r| {
                // TAP has the suites as what a result is within.
                let by_node = r.within == ["test"];
                let around = if by_node { r.suites } else { r.within };
                let is_here = (by_node || r.suites.is_empty())
                    && around.len() == script.scope.len()
                    && around
                        .iter()
                        .zip(&script.scope)
                        .all(|(a, (s, _))| squeeze(a) == *s);
                r.outcome == outcome && (exact || by_node) && is_here == here
            })
        };
        let (skipped, passed) = (any(true, Outcome::Ignored), any(true, Outcome::Passed));
        if skipped && !passed && any(false, Outcome::Passed) {
            self.weak.append(&mut self.sure);
            self.against = Some(OTHER_SUITE);
            return;
        }
        // One that passed where the test is declared is the test's.
        if passed && (script.scope.is_empty() || !skipped) {
            return;
        }
        let suites = |r: usize| JsResult::new(&seen[r]).class;
        let skipped: BTreeSet<String> = self
            .sure
            .iter()
            .filter(|&&r| seen[r].outcome == Outcome::Ignored)
            .map(|&r| suites(r))
            // `for (const name of all) suite(name, …)` has one test.
            .filter(|s| {
                s.split(BETWEEN)
                    .any(|title| script.file.is_called_with(title))
            })
            .collect();
        let other = |r: &usize| {
            let class = suites(*r);
            seen[*r].outcome == Outcome::Passed && !class.is_empty() && !skipped.contains(&class)
        };
        if !skipped.is_empty() && self.sure.iter().any(other) {
            self.weak.append(&mut self.sure);
            self.against = Some(OTHER_SUITE);
        }
    }

    /// A test passes when it did, or a case of it, and nothing of it
    /// failed. The pass of a test whose subtests were all skipped counts
    /// when it asserts something `itself`. A test that was skipped where it
    /// is declared ran when a class that inherits it passed it: that is what
    /// an abstract base is for.
    fn says(
        &self,
        seen: &[Seen<'_>],
        hollow: &[bool],
        itself: &dyn Fn() -> bool,
    ) -> (Observation, Option<&'static str>) {
        let any = |rs: &[usize], o: Outcome| rs.iter().any(|&r| seen[r].outcome == o);
        if self.sure.is_empty() && !self.heirs.is_empty() {
            let own = Self {
                sure: self.heirs.clone(),
                heirs: Vec::new(),
                ..self.clone()
            };
            return own.says(seen, hollow, itself);
        }
        if any(&self.heirs, Outcome::Failed) {
            return (Observation::Failed, None);
        }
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
            if any(&self.heirs, Outcome::Passed) {
                return (Observation::Passed, None);
            }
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
    seen: &[Seen<'_>],
    tests: &[TestCase],
    langs: &[Option<Language>],
    rooted: Rooted,
    tree: &Tree<'_>,
    own: &mut [Own],
) {
    let with_subtests = std::cell::OnceCell::new();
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
            let all = with_subtests.get_or_init(|| -> Vec<usize> {
                let python = (0..tests.len()).filter(|&i| langs[i] == Some(Language::Python));
                python
                    .filter(|&i| {
                        let text = tree.texts.get(&tests[i].file);
                        places::has_subtests(text.of(&tests[i]))
                    })
                    .collect()
            });
            for &i in all {
                own[i].subtests.push(r);
            }
        }
    }
}

/// Which passes are of a test whose every subtest was skipped: Go's
/// `TestA/b` below `TestA`, and node's `b` within `a`.
fn hollow_passes(seen: &[Seen<'_>]) -> Vec<bool> {
    const SEP: char = subtests::SEP;
    let paths: Vec<String> = seen.iter().map(subtests::path_of).collect();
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
    if all(Outcome::Passed)
        && tree.in_one_build(members, tests, passes_of(members, rs, seen, tests))
    {
        return Some(Observation::Passed);
    }
    Some(Observation::Ambiguous)
}

/// How often these tests passed, without their subtests.
fn passes_of(members: &[usize], rs: &[usize], seen: &[Seen<'_>], tests: &[TestCase]) -> usize {
    let whole = |r: &&usize| {
        let name = seen[**r].name.trim();
        members
            .iter()
            .any(|&t| name == tests[t].name || tests[t].reported_as.iter().any(|n| n == name))
    };
    rs.iter().filter(whole).map(|&r| seen[r].times).sum()
}

/// Gradle reports a case of a `@ParameterizedTest` as `[1] 5, 10`, with its
/// class and not its method. When all of a class ran, one report has the
/// first case of each; two tasks that run the same class write two reports,
/// and what is missing in one is not made up for by the other. A class that
/// runs several times has a first case each time: that says nothing where it
/// has more than one such test. Returns the tests of which that is all that is known.
fn unnamed_invocations(
    obs: &ObservedTests,
    tests: &[TestCase],
    rooted: Rooted,
    tree: &Tree<'_>,
    by_test: &mut [Observation],
) -> Vec<usize> {
    let mut unclear = Vec::new();
    let cases: Vec<&LocatedResult> = obs
        .located
        .iter()
        .filter(|r| case_number(&r.name).is_some())
        .collect();
    if cases.is_empty() {
        return unclear;
    }
    type Place<'a> = (&'a str, &'a [String]);
    let mut classes: BTreeMap<Place<'_>, Vec<usize>> = BTreeMap::new();
    let mut files: BTreeMap<&[String], BTreeSet<&str>> = BTreeMap::new();
    for (i, t) in tests.iter().enumerate() {
        if t.kind == TestKind::Parameterised
            && !t.skipped
            && (t.file.ends_with(".java") || t.file.ends_with(".kt"))
        {
            classes.entry((&t.file, &t.scope)).or_default().push(i);
            files.entry(&t.scope).or_default().insert(&t.file);
        }
    }
    let mut places: BTreeMap<Place<'_>, Vec<&LocatedResult>> = BTreeMap::new();
    for r in cases {
        places.entry((&r.file, &r.within)).or_default().push(r);
    }
    // Those that the report itself says were skipped: `db(int)`.
    let mut skipped: BTreeSet<(Place<'_>, &str)> = BTreeSet::new();
    for r in &obs.located {
        let place = (r.file.as_str(), r.within.as_slice());
        if !matches!(r.outcome.as_str(), "passed" | "failed") && places.contains_key(&place) {
            let end = r.name.find('(').unwrap_or(r.name.len());
            skipped.insert((place, r.name[..end].trim()));
        }
    }
    // A class fits by its last name, or by none.
    let mut by_class: BTreeMap<&str, Vec<Place<'_>>> = BTreeMap::new();
    for &place in places.keys() {
        let last = class_parts(place.1).pop().unwrap_or_default();
        by_class.entry(last).or_default().push(place);
    }
    for (&(file, scope), members) in &classes {
        let mut said: Option<Observation> = None;
        let stem = file.rsplit('/').next().and_then(|n| n.strip_suffix(".kt"));
        let facade = stem.map(|s| format!("{s}Kt")).unwrap_or_default();
        let names: BTreeSet<&str> = [scope.last().map_or("", String::as_str), &facade, ""].into();
        for &(at, within) in names.iter().filter_map(|n| by_class.get(n)).flatten() {
            if class_fit(&class_parts(within), scope, file) <= INHERITED
                || (!at.is_empty() && file_fit(at, file, rooted, tree) == 0)
            {
                continue;
            }
            let cases = &places[&(at, within)];
            // What the class has from others is reported with its own.
            let seen = Seen {
                name: "",
                file: at,
                within,
                suites: &[],
                line: None,
                outcome: Outcome::Passed,
                times: 1,
                of: None,
                as_suite: false,
            };
            let first = obs
                .hints
                .first_cases
                .get(&(at.to_string(), within.to_vec()));
            let first = first.copied().unwrap_or(0) as usize;
            let ran = |t: &&usize| !skipped.contains(&((at, within), tests[**t].name.as_str()));
            let expected = members.iter().filter(ran).count();
            // Without a file it can be the class of another source set.
            let known = !at.is_empty() || files.get(scope).is_none_or(|f| f.len() == 1);
            // Of a class that runs again, only a test that is alone in it.
            let alone = |n: usize| n == 1 || !tree.runs_again(scope);
            let enough = || {
                let others = classes.iter().filter(|((_, other), _)| *other != scope);
                let inherited: usize = others
                    .filter(|(_, of)| {
                        matches!(tree.relation(&seen, &tests[of[0]]), Relation::Heir(_))
                    })
                    .map(|(_, of)| of.len())
                    .sum();
                first >= expected + inherited && alone(expected + inherited)
            };
            let here = if cases.iter().any(|r| r.outcome == "failed") {
                Observation::Failed
            } else if known && first >= expected && enough() {
                Observation::Passed
            } else {
                Observation::Ambiguous
            };
            said = Some(match (said, here) {
                (Some(Observation::Failed), _) | (_, Observation::Failed) => Observation::Failed,
                (Some(Observation::Passed), _) | (_, Observation::Passed) => Observation::Passed,
                _ => here,
            });
        }
        for &t in members {
            if by_test[t] == Observation::NotObserved
                && let Some(said) = said
            {
                by_test[t] = said;
                if said == Observation::Ambiguous {
                    unclear.push(t);
                }
            }
        }
    }
    unclear
}

/// The number of a case that is reported without its test: `[1] 5, 10`.
pub(crate) fn case_number(name: &str) -> Option<u32> {
    name.strip_prefix('[')?.split_once(']')?.0.parse().ok()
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
    let parts = placeholders(name)?;
    let text = parts
        .iter()
        .flat_map(|p| p.chars())
        .filter(|c| c.is_alphanumeric())
        .count();
    (text >= 3).then_some(parts)
}

/// The parts of a title around its placeholders, `None` when it has none.
fn placeholders(name: &str) -> Option<Vec<String>> {
    placeholders_in(name).map(|(parts, _)| parts)
}

/// The same with the placeholders: `%s`, `$name`.
fn placeholders_in(name: &str) -> Option<(Vec<String>, Vec<&str>)> {
    let mut parts = vec![String::new()];
    let mut held = Vec::new();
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
                held.push(&rest[..n]);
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
    (!held.is_empty()).then_some((parts, held))
}

/// Whether `name` has the fixed parts in order, ending in the last one. A
/// suite's title may come first.
fn fits_pattern(name: &str, parts: &[String]) -> bool {
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return false;
    };
    if !name.ends_with(last.as_str()) {
        return false;
    }
    let mut at = 0;
    for p in parts {
        let Some(i) = name[at..].find(p.as_str()) else {
            return false;
        };
        at += i + p.len();
    }
    name.starts_with(first.as_str())
        || name
            .match_indices(' ')
            .any(|(i, _)| name[i + 1..].starts_with(first.as_str()))
}

/// Which tests a result is about, and how that is known.
#[derive(Default)]
struct Fit {
    tests: BTreeSet<usize>,
    /// What speaks against it.
    weak: Option<&'static str>,
    /// It ran in a class that has the test from the one it is declared in.
    heir: bool,
}

/// The candidates that `r` fits best, and what speaks against that fit.
fn best(
    r: &Seen<'_>,
    candidates: &BTreeSet<usize>,
    several: bool,
    tests: &[TestCase],
    langs: &[Option<Language>],
    rooted: Rooted,
    tree: &Tree<'_>,
) -> Fit {
    let js = std::cell::OnceCell::new();
    let mut top = 0;
    let mut out = BTreeSet::new();
    // Those that only a class of another name can have run.
    let mut elsewhere: Vec<usize> = Vec::new();
    for &i in candidates {
        let s = match langs[i] {
            Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
                let r = js.get_or_init(|| JsResult::new(r));
                fit_js(r, &tests[i], &tree.scripts[i], rooted, tree)
            }
            Some(Language::Rust) => fit_rust(r, &tests[i], &tree.crates[i], tree),
            lang => fit(r, &tests[i], lang, rooted, tree),
        };
        if s > 0 && s % 100 == INHERITED && has_classes(langs[i]) {
            elsewhere.push(i);
            continue;
        }
        if s == 0 || s < top {
            continue;
        }
        if s > top {
            top = s;
            out.clear();
        }
        out.insert(i);
    }
    if out.iter().all(|&i| langs[i] == Some(Language::Go)) {
        tree.leave_out_unbuilt(&mut out, tests, r);
    }
    if !out.is_empty() {
        let mut weak = weak(top);
        // A suite of a name that the source does not have, and several tests
        // that it can have reported.
        if top % 100 == UNKNOWN_GROUP
            && out.iter().all(|&i| langs[i] == Some(Language::Ruby))
            && several
        {
            weak = Some(OTHER_CLASS);
        }
        return Fit {
            tests: out,
            weak,
            heir: false,
        };
    }
    // A class that is known to have the test is nearer than any file: the
    // one beside it may have a test of its own with the name.
    let related: Vec<(Relation, usize)> = elsewhere
        .iter()
        .map(|&i| (tree.relation(r, &tests[i]), i))
        .filter(|(how, _)| *how != Relation::None)
        .collect();
    let Some(nearest) = related.iter().map(|(how, _)| *how).min() else {
        return Fit::default();
    };
    let heir = matches!(nearest, Relation::Heir(_));
    let nearest: BTreeSet<usize> = related
        .iter()
        .filter(|(how, _)| *how == nearest)
        .map(|(_, i)| *i)
        .collect();
    // Two classes of one name in different files have it. The file of the
    // result is that of the heir, and does not say which it extends: what
    // `TestStore(test_base.TestStore)` is, a name alone does not tell.
    let namesake = |i: usize| {
        let t = &tests[i];
        elsewhere.iter().any(|&o| {
            let o = &tests[o];
            o.file != t.file && o.scope.last() == t.scope.last()
        })
    };
    let weak =
        (heir && nearest.len() == 1 && nearest.iter().any(|&i| namesake(i))).then_some(OTHER_CLASS);
    // A class that no file declares is made when the tests run, as
    // `parameterized_class` does: it has the test of the only one that fits.
    Fit {
        tests: nearest,
        weak,
        heir,
    }
}

/// Whether a test of this language can run in another class than its own.
fn has_classes(lang: Option<Language>) -> bool {
    matches!(
        lang,
        Some(
            Language::Python
                | Language::Java
                | Language::Kotlin
                | Language::CSharp
                | Language::Ruby
        )
    )
}

/// How the class that a result names has a test of another one, the nearest
/// first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Relation {
    /// It extends or includes the test's class, this many steps away.
    Heir(u32),
    /// It is around the test's class, or the result names no class.
    Around,
    /// No file declares it.
    Unknown,
    /// It is another class.
    None,
}

/// Ruby: the result is in a class or group that the source does not name.
const UNKNOWN_GROUP: u32 = 5;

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
    /// For a class that the file imports: the module it is from.
    from: Option<String>,
    /// What a Python class has of its own.
    own: BTreeSet<String>,
    /// It runs once for each of its arguments: `@ParameterizedClass`.
    again: bool,
}

impl Class {
    /// Whether it is in `package`, which may start later or end with the
    /// class around it.
    fn is_in(&self, package: &[&str]) -> bool {
        let own = borrowed(&self.package);
        let stem = parts(&self.file)
            .pop()
            .and_then(|n| n.split('.').next())
            .unwrap_or_default();
        !own.is_empty()
            && (own.ends_with(package)
                || package.ends_with(&own)
                || (package.starts_with(&own) && package.get(own.len()) == Some(&stem)))
    }
}

/// The project's classes by name.
type Classes = HashMap<String, Vec<Class>>;

/// The project's files, read when a result asks for them.
struct Project<'a> {
    root: Option<&'a Path>,
    /// Those that have a test in the list.
    own: BTreeSet<&'a str>,
    texts: places::Texts<'a>,
    /// Titles that tests of JavaScript files can have.
    titles: std::cell::OnceCell<titles::Titles>,
    lists: Option<titles::Lists<'a>>,
}

impl<'a> Project<'a> {
    fn new(root: Option<&'a Path>, tests: &'a [TestCase]) -> Self {
        Self {
            root,
            own: tests.iter().map(|t| t.file.as_str()).collect(),
            texts: places::Texts::new(root),
            titles: std::cell::OnceCell::new(),
            lists: root.map(titles::Lists::new),
        }
    }

    fn titles(&self) -> Option<&titles::Titles> {
        let (root, lists) = (self.root?, self.lists.as_ref()?);
        let new = || titles::Titles::new(root, &self.own, lists);
        Some(self.titles.get_or_init(new))
    }
}

/// What the project's files say about where results are from.
struct Tree<'a> {
    project: Project<'a>,
    /// Paths in results that name a file which has no test in the list.
    elsewhere: BTreeSet<String>,
    /// Go modules, and the directory of each.
    modules: Vec<(String, String)>,
    go: go_build::GoRun,
    cargo: places::Cargo,
    classes: std::cell::OnceCell<Classes>,
    /// What the class that was asked about last extends, by hashes: a result
    /// is compared with every test of its name.
    extends: std::cell::RefCell<(String, HashSet<u64>)>,
    /// How many Python classes have a member of a name.
    members: std::cell::OnceCell<HashMap<String, usize>>,
    /// The test of another file that can have the title of one, by its file
    /// and line.
    elsewhere_too: std::cell::RefCell<HashMap<(String, usize), titles::Elsewhere>>,
    /// How often the test files of a Go directory declare each function.
    functions: std::cell::RefCell<HashMap<String, HashMap<String, usize>>>,
    /// The `@DisplayName` of each class of a file.
    displayed: std::cell::RefCell<HashMap<String, std::rc::Rc<HashMap<String, String>>>>,
    /// What the results are compared with, for each test in the list.
    scripts: Vec<Script>,
    crates: Vec<places::Crate>,
    /// Every result says exactly which suites it is in.
    exact_suites: bool,
    /// Every result names the same class, as jest-junit does when it is told
    /// to write a fixed one.
    one_class: bool,
}

impl<'a> std::ops::Deref for Tree<'a> {
    type Target = Project<'a>;

    fn deref(&self) -> &Project<'a> {
        &self.project
    }
}

impl<'a> Tree<'a> {
    fn new(
        project: Project<'a>,
        command: Option<&str>,
        obs: &ObservedTests,
        seen: &[Seen<'_>],
        tests: &'a [TestCase],
        langs: &[Option<Language>],
    ) -> Self {
        let (root, own) = (project.root, &project.own);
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
        let mut files: HashMap<&str, std::rc::Rc<titles::ScriptFile>> = HashMap::new();
        let mut crates: HashMap<&str, places::Crate> = HashMap::new();
        let scripts = tests
            .iter()
            .zip(langs)
            .map(|(t, lang)| match lang {
                Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
                    let file = files
                        .entry(&t.file)
                        .or_insert_with(|| titles::ScriptFile::new(root, &t.file).into());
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
            project,
            elsewhere,
            modules: if go {
                crate::observed::go_modules(root)
            } else {
                Vec::new()
            },
            go: go_build::GoRun::new(command),
            cargo,
            classes: std::cell::OnceCell::new(),
            extends: Default::default(),
            members: Default::default(),
            elsewhere_too: Default::default(),
            functions: Default::default(),
            displayed: Default::default(),
            scripts,
            crates,
            exact_suites: obs.formats == ["tap"],
            one_class: {
                let mut all = seen.iter().map(|r| r.within);
                let first = all.next();
                seen.len() > 1 && all.all(|w| Some(w) == first)
            },
        }
    }

    /// Of Go tests with one name in one package, leaves out those that the
    /// build does not have: a file for another system, or one whose tag is
    /// not set. A tag can be set where nobody sees it (`GOENV`, a sourced
    /// file): when no other file has the test, its result `r` settles that.
    fn leave_out_unbuilt(&self, members: &mut BTreeSet<usize>, tests: &[TestCase], r: &Seen<'_>) {
        let Some(root) = self.root else { return };
        if members.is_empty() {
            return;
        }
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
        // A file that is in no build ran nothing, also when it is the only
        // one that is known to have the test.
        let located = !r.file.is_empty() || !r.within.is_empty();
        if kept.is_empty() && located && r.outcome != Outcome::Ignored && members.len() == 1 {
            let only = members.iter().all(|&i| {
                self.declared_in(&first.clone().unwrap_or_default().join("/"), &tests[i].name) == 1
            });
            if only {
                return;
            }
        }
        *members = kept;
    }

    /// How often the test files of a Go directory declare a function or
    /// method of this name.
    fn declared_in(&self, dir: &str, name: &str) -> usize {
        static FUNC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?m)^func\s+(?:\([^()]*\)\s*)?(\w+)\s*[\[(]")
                .expect("a valid pattern")
        });
        let mut known = self.functions.borrow_mut();
        let of = known.entry(dir.to_string()).or_insert_with(|| {
            let mut out: HashMap<String, usize> = HashMap::new();
            let all = self.root.map(|r| std::fs::read_dir(r.join(dir)));
            for e in all.into_iter().flatten().flatten().flatten() {
                let name = e.file_name().into_string().unwrap_or_default();
                if name.ends_with("_test.go") {
                    let rel = if dir.is_empty() {
                        name
                    } else {
                        format!("{dir}/{name}")
                    };
                    for c in FUNC.captures_iter(&self.texts.get(&rel).whole) {
                        *out.entry(c[1].to_string()).or_default() += 1;
                    }
                }
            }
            out
        });
        of.get(name).copied().unwrap_or(0)
    }

    /// Whether one build has every one of these Go tests, and `passes` are
    /// enough for each: `package a` and `package a_test` in a directory are
    /// linked into one binary, which prints a line for both.
    fn in_one_build(&self, members: &[usize], tests: &[TestCase], passes: usize) -> bool {
        let Some(root) = self.root else { return false };
        if passes < members.len() * self.go.times() {
            return false;
        }
        let mut packages = BTreeSet::new();
        members.iter().all(|&i| {
            tests[i].file.ends_with(".go") && {
                let (built, package) = self.go.builds(root, &tests[i].file);
                built == Some(true) && packages.insert(package)
            }
        })
    }

    /// Whether test `t` is one of those that are surely built, and there are
    /// just as many passes as these had to print: one more test in the build
    /// would have printed one more line.
    fn has_all_passes(
        &self,
        t: usize,
        members: &[usize],
        rs: &[usize],
        seen: &[Seen<'_>],
        tests: &[TestCase],
    ) -> bool {
        let Some(root) = self.root else { return false };
        if !tests[t].file.ends_with(".go") || rs.iter().any(|&r| seen[r].outcome != Outcome::Passed)
        {
            return false;
        }
        let sure: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&i| self.go.builds(root, &tests[i].file).0 == Some(true))
            .collect();
        let passes = passes_of(members, rs, seen, tests);
        sure.contains(&t)
            && passes == sure.len() * self.go.times()
            && self.in_one_build(&sure, tests, passes)
    }

    fn is_class(&self, name: &str) -> bool {
        self.root.is_some_and(|root| {
            self.classes
                .get_or_init(|| classes_of(root))
                .contains_key(name)
        })
    }

    /// Whether a JavaScript file without a test in the list has a test with
    /// this title in these suites, or one other than that of `t` can have
    /// made it up.
    fn has_title_elsewhere(&self, name: &str, title: &str, suites: &[&str], t: &TestCase) -> bool {
        let found = self
            .root
            .zip(self.titles())
            .and_then(|(root, all)| all.elsewhere(root, name, title, suites, &t.file));
        let Some(found) = found else { return false };
        let key = (t.file.clone(), t.line);
        self.elsewhere_too.borrow_mut().entry(key).or_insert(found);
        true
    }

    /// What keeps `t` from being credited, for people.
    fn reason(&self, why: &'static str, t: &TestCase) -> String {
        let known = self.elsewhere_too.borrow();
        let key = (t.file.clone(), t.line);
        match known.get(&key).filter(|_| why == OTHER_FILE) {
            Some(titles::Elsewhere { file, data }) => {
                let data = data.as_ref();
                let data =
                    data.map_or(String::new(), |d| format!(", which reads titles from {d},"));
                format!(
                    "its result names no file, and a test of {file}{data} can have its title. Give the test a title of its own, or use an output that names the file of each test, as node's `junit` reporter does from Node 24 on"
                )
            }
            None => why.to_string(),
        }
    }

    /// Whether one of these classes, or one that it extends, runs once for
    /// each of its arguments.
    fn runs_again(&self, scope: &[String]) -> bool {
        let Some(root) = self.root else { return false };
        let classes = self.classes.get_or_init(|| classes_of(root));
        let mut open: Vec<&str> = scope.iter().map(String::as_str).collect();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while let Some(name) = open.pop() {
            if !done.insert(name) {
                continue;
            }
            for c in classes.get(name).into_iter().flatten() {
                if c.again {
                    return true;
                }
                open.extend(c.bases.iter().map(String::as_str));
            }
        }
        false
    }

    /// The `@DisplayName` of each class of a file: Surefire can give it in
    /// the place of the class.
    fn displayed(&self, file: &str) -> std::rc::Rc<HashMap<String, String>> {
        static NAMED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
                r#"@DisplayName\s*\(\s*"((?:[^"\\]|\\.)*)"\s*\)\s*(?:@[\w.]+(?:\s*\((?:[^()"]|"(?:[^"\\]|\\.)*")*\))?\s*|(?:public|protected|private|internal|static|final|abstract|open|inner|sealed|strictfp)\s+)*(?:class|interface|record)\s+(\w+)"#,
            )
            .expect("a valid pattern")
        });
        let mut known = self.displayed.borrow_mut();
        let of = known.entry(file.to_string()).or_insert_with(|| {
            let text = self.texts.get(file);
            let all = NAMED.captures_iter(&text.whole);
            let plain = |s: &str| squeeze(&s.replace("\\\"", "\""));
            all.map(|c| (c[2].to_string(), plain(&c[1])))
                .collect::<HashMap<_, _>>()
                .into()
        });
        of.clone()
    }

    /// Whether a class of the name `heir` can extend one of the name `base`.
    fn can_extend(&self, classes: &Classes, heir: &str, base: &str) -> bool {
        self.above(classes, heir).contains(&hash_of(base))
    }

    /// The names of the classes that `heir` can extend, as [`hash_of`] them.
    fn above(&self, classes: &Classes, heir: &str) -> std::cell::Ref<'_, HashSet<u64>> {
        if self.extends.borrow().0 == heir {
            return std::cell::Ref::map(self.extends.borrow(), |last| &last.1);
        }
        let mut last = self.extends.borrow_mut();
        let mut all = HashSet::new();
        let mut open = vec![heir];
        while let Some(name) = open.pop() {
            for b in classes
                .get(name)
                .into_iter()
                .flatten()
                .flat_map(|c| &c.bases)
            {
                if all.insert(hash_of(b)) {
                    open.push(b);
                }
            }
        }
        *last = (heir.to_string(), all);
        drop(last);
        std::cell::Ref::map(self.extends.borrow(), |last| &last.1)
    }

    /// The class that pytest names in `r`, when the project declares it. A
    /// Python test in a class can then only be that of `r` when it stands in
    /// this one or in one that is [`Tree::above`] it: [`Tree::relation`]
    /// has nothing for the others.
    fn declared_class<'r>(&self, r: &Seen<'r>) -> Option<&'r str> {
        let root = self.root?;
        if r.line.is_some() || (r.file.is_empty() && !r.within.is_empty()) {
            return None;
        }
        let heir = pytest_name(r)?.rsplit("::").nth(1)?;
        let classes = self.classes.get_or_init(|| classes_of(root));
        classes.contains_key(heir).then_some(heir)
    }

    /// Whether a Python class has, by the order of its bases, another method
    /// `name` before that of the class `base`. Only where each name is of
    /// one class.
    fn is_overridden<'c>(classes: &'c Classes, heir: &str, base: &str, name: &str) -> bool {
        let class = |of: &str| -> Option<(String, &'c Class)> {
            let (mut of, _) = classes.get_key_value(of)?;
            for _ in 0..8 {
                let all = classes.get(of)?;
                let mut real = all.iter().filter(|c| c.from.is_none());
                match (real.next(), real.next()) {
                    (Some(c), None) => return Some((of.to_string(), c)),
                    (Some(_), Some(_)) => return None,
                    // `from a import TestA as Base`.
                    (None, _) => {
                        let next = all.first()?.bases.first()?;
                        if next == of {
                            return None;
                        }
                        of = next;
                    }
                }
            }
            None
        };
        // The bases from the last to the first, each after its own: backwards
        // that is the order in which Python looks.
        let mut order: Vec<(String, &Class)> = Vec::new();
        let mut done: BTreeSet<String> = BTreeSet::new();
        let mut open = vec![(heir.to_string(), false)];
        while let Some((of, seen)) = open.pop() {
            let Some((of, c)) = class(&of) else {
                // One from a library has no test of the project.
                if classes.contains_key(&of) {
                    return false;
                }
                continue;
            };
            if seen {
                order.push((of, c));
                continue;
            }
            if !done.insert(of.clone()) {
                continue;
            }
            open.push((of, true));
            open.extend(c.bases.iter().map(|b| (b.clone(), false)));
        }
        let mut before = order.iter().rev().take_while(|(of, _)| of != base);
        before.any(|(_, c)| c.own.contains(name))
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

    /// How the class that `r` names has `t` from the class it is declared
    /// in, going by the project's own class declarations.
    fn relation(&self, r: &Seen<'_>, t: &TestCase) -> Relation {
        let Some(root) = self.root else {
            return Relation::Around;
        };
        let Some(base) = t.scope.last() else {
            return Relation::Around;
        };
        let within = plain_classes(r.within, &t.file);
        let mut said = class_parts(&within);
        let mut names: Vec<&str> = match pytest_name(r) {
            Some(name) => name.split("::").collect(),
            None => Vec::new(),
        };
        names.pop();
        let by_file = !names.is_empty();
        if by_file {
            said = names;
        }
        let Some((&heir, package)) = said.split_last() else {
            return Relation::Around;
        };
        // The class around the test's own one, if it is of the same file.
        if heir != base && t.scope.windows(said.len()).any(|w| w == said) {
            let (its, file) = (parts(r.file), parts(&t.file));
            if its.is_empty() || file.ends_with(&its) || its.ends_with(&file) {
                return Relation::Around;
            }
        }
        let classes = self.classes.get_or_init(|| classes_of(root));
        if classes.contains_key(heir) && !self.can_extend(classes, heir, base) {
            return Relation::None;
        }
        let compiled = [".java", ".kt", ".cs"].iter().any(|e| t.file.ends_with(e));
        let mut open: std::collections::VecDeque<(&str, u32)> = [(heir, 0)].into();
        let mut done = BTreeSet::new();
        while let Some((name, steps)) = open.pop_front() {
            let first = steps == 0;
            let Some(all) = classes.get(name) else {
                if first {
                    return if compiled && !package.is_empty() {
                        Relation::None
                    } else {
                        Relation::Unknown
                    };
                }
                continue;
            };
            if !done.insert((name, first)) {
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
                        !by_file && !package.is_empty() && c.is_in(package)
                    }
                })
                .collect();
            let of = if here.is_empty() {
                all.iter().collect()
            } else {
                here
            };
            for c in of {
                for b in &c.bases {
                    // The file may declare or import what it extends: a
                    // class of that name elsewhere is another one.
                    let mut near = classes
                        .get(b.as_str())
                        .into_iter()
                        .flatten()
                        .filter(|o| o.file == c.file)
                        .peekable();
                    let is = near.peek().is_none()
                        || near.any(|o| match &o.from {
                            Some(m) => is_module(&t.file, m),
                            None => o.file == t.file,
                        });
                    if b == base && is {
                        let python = t.file.ends_with(".py");
                        let several = || {
                            let members = self.members.get_or_init(|| {
                                let mut out = HashMap::new();
                                for m in classes.values().flatten().flat_map(|c| &c.own) {
                                    *out.entry(m.clone()).or_default() += 1;
                                }
                                out
                            });
                            members.get(&t.name).is_some_and(|n| *n > 1)
                        };
                        if python && several() && Self::is_overridden(classes, heir, base, &t.name)
                        {
                            return Relation::None;
                        }
                        return Relation::Heir(steps + 1);
                    }
                    open.push_back((b, steps + 1));
                }
            }
        }
        Relation::None
    }
}

/// Whether the Python module `module`, or a package that passes it on, can
/// be `file`.
fn is_module(file: &str, module: &str) -> bool {
    let path = parts(file.strip_suffix(".py").unwrap_or(file));
    module
        .rsplit('.')
        .find(|p| !p.is_empty())
        .is_none_or(|last| path.contains(&last))
}

/// What NUnit and xUnit write after the name of a class that runs with
/// arguments is not of its name: `PayTests("redis")`, `` PayTests`1[Int32] ``.
fn plain_classes<'a>(within: &'a [String], file: &str) -> std::borrow::Cow<'a, [String]> {
    let marks = ['(', '<', '[', '`'];
    if !file.ends_with(".cs") || !within.iter().any(|w| w.contains(marks)) {
        return within.into();
    }
    let plain = |w: &String| {
        let mut out = String::with_capacity(w.len());
        let mut depth = 0usize;
        let mut quoted = false;
        let mut number = false;
        for c in w.chars() {
            number &= c.is_ascii_digit();
            match c {
                '"' if depth > 0 => quoted = !quoted,
                _ if quoted => {}
                '(' | '<' | '[' => depth += 1,
                ')' | '>' | ']' => depth = depth.saturating_sub(1),
                '`' => number = true,
                _ if depth == 0 && !number => out.push(c),
                _ => {}
            }
        }
        out
    };
    within.iter().map(plain).collect::<Vec<_>>().into()
}

/// A name of a class, for a set of many.
fn hash_of(name: &str) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(name)
}

/// The tests of one name: the Python ones by each class around them, and
/// all others.
#[derive(Default)]
struct ByClass {
    of: HashMap<u64, Vec<usize>>,
    others: Vec<usize>,
}

impl ByClass {
    fn new(all: &[usize], tests: &[TestCase], langs: &[Option<Language>]) -> Self {
        let mut out = Self::default();
        for &i in all {
            if langs[i] != Some(Language::Python) || tests[i].scope.is_empty() {
                out.others.push(i);
                continue;
            }
            for class in &tests[i].scope {
                out.of.entry(hash_of(class)).or_default().push(i);
            }
        }
        out
    }
}

/// The name of a result as pytest writes it, without its parameters.
fn pytest_name<'a>(r: &Seen<'a>) -> Option<&'a str> {
    let id = r.name.trim();
    let bare = match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    };
    bare.contains("::").then_some(bare)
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
    let imported = pattern(
        r"(?m)^[ \t]*from[ \t]+([\w.]+)[ \t]+import[ \t]+(\([^)]*\)|(?:[^\n#\\]|\\\r?\n)*)",
    );
    // `TestA = type("TestA", (Contract,), {…})`.
    let made = pattern(r"\b(\w+)\s*=\s*(?:type|types\.new_class)\s*\(\s*[^,()]*,\s*\(([^()]*)\)");
    // Annotations may stand between the two.
    let again = pattern(
        r#"@(?:ParameterizedClass|ClassTemplate)\b(?:"(?:[^"\\]|\\.)*"|\{[^{}]*\}|[^{};"])*?\bclass\s+(\w+)"#,
    );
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
        let mut add = |name: &str, bases: Vec<String>, from: Option<String>, own, again| {
            out.entry(name.to_string()).or_default().push(Class {
                file: rel.clone(),
                package: place.clone(),
                bases,
                from,
                own,
                again,
            });
        };
        let mut add_from = |name: &str, bases: Vec<String>, from: Option<String>| {
            add(name, bases, from, BTreeSet::new(), false);
        };
        let last = |s: &str| s.rsplit("::").next().unwrap_or(s).to_string();
        let words = |s: &str| -> Vec<String> {
            s.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty() && !matches!(*w, "extends" | "implements"))
                .map(str::to_string)
                .collect()
        };
        if lang == Some(Language::Ruby) {
            let shared: Vec<String> = included.captures_iter(&text).map(|c| last(&c[1])).collect();
            for c in ruby.captures_iter(&text) {
                let base = c.get(2).map(|b| last(b.as_str()));
                add_from(
                    &c[1],
                    base.into_iter().chain(shared.clone()).collect(),
                    None,
                );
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
        let python = lang == Some(Language::Python);
        let mut own = if python {
            places::python_members(&text)
        } else {
            HashMap::new()
        };
        let again: BTreeSet<String> = again
            .captures_iter(if python { "" } else { &text })
            .map(|c| c[1].to_string())
            .collect();
        for (name, head) in heads {
            let at = name.as_ptr() as usize - text.as_ptr() as usize;
            let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let own = own.remove(&line).unwrap_or_default();
            add(name, words(head), None, own, again.contains(name));
        }
        let mut add_from = |name: &str, bases: Vec<String>, from: Option<String>| {
            add(name, bases, from, BTreeSet::new(), false);
        };
        if lang == Some(Language::Python) {
            for c in made.captures_iter(&text) {
                add_from(&c[1], words(&c[2]), None);
            }
            for c in imported.captures_iter(&text) {
                for item in c[2].trim_matches(['(', ')']).split(',') {
                    let mut w = item.split_whitespace().filter(|w| *w != "\\");
                    let Some(name) = w.next() else { continue };
                    let own = w.nth(1).unwrap_or(name);
                    add_from(own, vec![name.to_string()], Some(c[1].to_string()));
                }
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
    // Parameters may hold anything, `::` included.
    let id = r.name.trim();
    let bare = pytest_name(r).unwrap_or(match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    });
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
            // Also under its own name, where another file imports it.
            0 if !scope.is_empty() && by_class > 0 => INHERITED,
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
    // `TestSuite/TestA` is a method of the suite before it is a subtest of
    // the function that runs it: the longest name that fits is the test's.
    let is = |own: &str| {
        let fits = name == own || name.strip_prefix(own).is_some_and(|x| x.starts_with('/'));
        fits.then(|| 1 + own.matches('/').count().min(7) as u32)
    };
    let named = if t.reported_as.is_empty() {
        is(&t.name)
    } else {
        t.reported_as.iter().filter_map(|n| is(n)).max()
    };
    let Some(long) = named else { return 0 };
    // Places are ten apart, so they weigh more than that.
    match go_place(r, t, tree) {
        0 => 0,
        place => place + long,
    }
}

/// How well the package of a result is that of `t`: 0 when it is another.
fn go_place(r: &Seen<'_>, t: &TestCase, tree: &Tree<'_>) -> u32 {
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
        10
    } else {
        // More than what [`weak`] gives a meaning.
        5 + 10 * common.min(7) as u32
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
    let within = plain_classes(r.within, &t.file);
    let mut class = class_fit(&class_parts(&within), &t.scope, &t.file);
    // Surefire can write the name that a class is displayed by.
    if class <= INHERITED
        && let Some(said) = r.within.last().map(|w| squeeze(w))
        && let Some(i) = {
            let shown = tree.displayed(&t.file);
            let is = |c: &String| shown.get(c) == Some(&said);
            t.scope.iter().rposition(is)
        }
    {
        class = if i + 1 == t.scope.len() { 40 } else { 35 };
    }
    if r.file.is_empty() {
        return class;
    }
    match file_fit(r.file, &t.file, rooted, tree) {
        0 if class == INHERITED => INHERITED,
        0 => 0,
        f => with_file(f, class),
    }
}

/// `text` from each of its words on.
fn ends(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(' ').map(|(i, _)| &text[i + 1..])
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
            Some(c) if tree.is_class(c) => INHERITED,
            Some(_) => UNKNOWN_GROUP,
        }
    } else if name == full {
        20
    } else {
        0
    };
    if by_name == 0 && r.line.is_none() {
        // `it "adds #{n}"`, with or without its groups before it.
        let whole = squeeze(r.name);
        if let Some(p) = title_pattern(t) {
            let groups = &full[..full.len() - own.len()];
            by_name = if fits_pattern(&whole, &p) {
                10
            } else if ends(&whole).any(|end| {
                fits_pattern(end, &p) && close(&whole[..whole.len() - end.len()]) == groups
            }) {
                20
            } else {
                0
            };
        }
        // An example that several groups share is reported with those.
        if by_name == 0
            && ends(&whole).any(|end| close(end) == own)
            && let Some(group) = tree.texts.group_of(t)
        {
            let user = if r.file.is_empty() { &t.file } else { r.file };
            return if tree.texts.includes(user, &group) {
                with_file(1, 20)
            } else {
                0
            };
        }
    }
    if r.file.is_empty() {
        return by_name;
    }
    let file = file_fit(r.file, &t.file, rooted, tree);
    if file == 0 {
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
    /// Those that its class names, which is about the test alone. jest-junit
    /// calls the `<testsuite>` of a whole file by its first `describe`.
    class: String,
    /// Node 22 wrote it, which lists each suite in the one around it.
    nested: bool,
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
        let telling = |s: &&str| !WHOLE.contains(&s.to_ascii_lowercase().as_str());
        let said: Vec<&str> = suites.iter().map(String::as_str).filter(telling).collect();
        let name = squeeze(r.name);
        let class: Vec<String> = r
            .within
            .iter()
            .filter(|w| !is_js_file(w))
            .map(|w| squeeze(w))
            .filter(|w| telling(&w.as_str()) && *w != name)
            .collect();
        Self {
            file,
            suites: !suites.is_empty(),
            said: said.join(BETWEEN),
            class: class.join(BETWEEN),
            nested: r.within == ["test"],
            name,
        }
    }
}

/// A test in JavaScript as results are compared with it.
#[derive(Default)]
struct Script {
    title: String,
    /// The suites around it, and whether the title of each is computed.
    scope: Vec<(String, bool)>,
    file: std::rc::Rc<titles::ScriptFile>,
}

impl Script {
    fn new(t: &TestCase, file: std::rc::Rc<titles::ScriptFile>) -> Self {
        // `${a}`, `%s`, `Button.name` and `NAME` are written out in the
        // report.
        let computed = |s: &str| {
            s.contains(['$', '%', '`'])
                || (s.contains('.') && !s.contains(' '))
                || file.names_a_suite(s)
                || !file.has(s)
        };
        Self {
            title: squeeze(&t.name),
            scope: t
                .scope
                .iter()
                .map(|s| squeeze(s))
                .map(|s| match file.value_of(&s) {
                    Some(value) => (value.to_string(), false),
                    None => {
                        let c = computed(&s);
                        (s, c)
                    }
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
            suite_fit(r, own, title, tree)
        }
    } else if !own.scope.is_empty() && seps.iter().any(|s| *name == joined(0, s)) {
        30
    } else if (1..own.scope.len()).any(|i| seps.iter().any(|s| *name == joined(i, s))) {
        if !r.suites {
            15
        } else {
            suite_fit(r, own, name, tree).min(15)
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
            let written = own.scope.iter().filter(|(_, computed)| !computed);
            written.map(|(s, _)| s.as_str()).collect()
        };
        return if by_name > WEAK_TITLE && tree.has_title_elsewhere(name, title, &suites, t) {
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
fn suite_fit(r: &JsResult<'_>, own: &Script, title: &str, tree: &Tree<'_>) -> u32 {
    if !r.class.is_empty() {
        let by_class = suites_in(&r.class, own, title, tree.exact_suites, false);
        // A class that is the same for all says nothing about this one.
        if by_class != WEAK || !tree.one_class {
            return by_class;
        }
    }
    suites_in(&r.said, own, title, tree.exact_suites, r.nested)
}

/// [`suite_fit`] for the suites `said`. Those that are `nested` have their
/// whole names in it: `refunds` is not `refunds twice`.
fn suites_in(said: &str, own: &Script, title: &str, exact: bool, nested: bool) -> u32 {
    // The parts are found in order, whatever stands between them.
    let mut rest = said;
    let mut other = String::new();
    let mut found = 0u32;
    let mut missing = false;
    let edge = |c: Option<char>| match nested {
        true => c.is_none_or(|c| BETWEEN.contains(c)),
        false => c.is_none_or(|c| !c.is_alphanumeric()),
    };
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
