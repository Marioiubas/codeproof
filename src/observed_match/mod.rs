//! Which test of the source a runner's result is about.
//!
//! The rule: a result is a test's by identity, not by rank. It credits a test
//! only when nothing else in the project can have made it, going by what the
//! result itself says: its file, package, module, class and suites. What else
//! can have made it is looked for in the whole project: tests that are not in
//! the list, titles that are made when the tests run, and the test's own file.
//! A doubt about one of those is a doubt about all of them, and the result
//! credits none. How well a name fits only puts in order what the result does
//! not exclude; it is never a reason to choose between two that it can be.
//! Counting does not help either: one test has several results when it is run
//! twice, reported twice or called with other arguments.
//!
//! - A path that exists is that file ([`paths`]).
//! - A class is followed through its bases, step by step ([`classes`]).
//! - A Rust module is the file that its crate declares ([`crates`]).
//! - A title is a test's when no other call can have it ([`titles`]).
//! - A test that the runner says was skipped did not pass because of a result
//!   that says less about where it is from.
//! - A name with a skip and a pass credits nobody, whatever the source and the
//!   command say, unless the results tell the two apart: by a file, a class, a
//!   package, the whole path of titles or a results file each ([`both`]).

mod advice;
mod beside;
mod classes;
mod crates;
mod files;
mod finished;
mod flow;
mod go_build;
mod identity;
#[cfg(test)]
mod letters;
mod made;
mod node_spec;
mod outside;
mod paths;
mod places;
mod reporters;
mod rootdir;
mod rows;
mod sessions;
mod skips;
mod starts;
mod subtests;
mod titles;
mod unread;

pub(crate) use advice::{
    Runners, is_unlisted, listed_beside, named_as_failed, names_each, not_named, skipped_beside,
};
pub(crate) use finished::Finished;
pub(crate) use go_build::{conditions, is_for_one_platform};
pub(crate) use made::runs_elsewhere;
pub(crate) use places::{ask_once, files, reading};
pub(crate) use skips::{CanSkip, Skipped, of as skipped_of, read as read_skips};

use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::model::{Finding, FindingKind, LocatedResult, ObservedTests, TestCase, TestKind};
use crate::observed::Observation;
use identity::{Named, Placed};
use std::borrow::Cow;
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
    /// Its name was skipped and passed in one place, or it is in a suite that
    /// was skipped: see [`ResultHints::both`].
    both: Option<&'a [usize]>,
}

/// A result as [`both`] needs it.
pub(crate) struct InRun<'a, At> {
    /// All that the results say of where it is.
    pub at: At,
    pub name: &'a str,
    pub passed: bool,
    pub skipped: bool,
}

/// For each result, whether its name has a skip and a pass in one place. A
/// runner gives a test one of the two, so such a name is that of two tests, or
/// of two cases, and what the source or the command says of titles does not
/// matter: neither result credits anybody.
///
/// Two runs, as of two tasks or two commands, are two suites here where the
/// results say that they are two, as two reports do: what one of them skipped
/// the other can have run. Where they do not, as in TAP, where a title has no
/// file, all that is printed is one run.
pub(crate) fn both<'a, At: Eq + std::hash::Hash>(
    results: impl Iterator<Item = InRun<'a, At>>,
) -> Vec<bool> {
    let mut skipped: HashMap<(usize, String), bool> = HashMap::new();
    let mut places: HashMap<At, usize> = HashMap::new();
    let mut all: Vec<(usize, &str, bool, bool)> = Vec::new();
    for r in results {
        let n = places.len();
        let at = *places.entry(r.at).or_insert(n);
        if r.skipped {
            skipped.insert((at, one_name(r.name)), false);
        }
        all.push((at, r.name, r.passed, r.skipped));
    }
    if skipped.is_empty() {
        return vec![false; all.len()];
    }
    let mut out: Vec<bool> = Vec::with_capacity(all.len());
    for &(at, name, passed, _) in &all {
        let whole = one_name(name);
        // A case of the method that was skipped: `refunds(1)`, `refunds[1]`.
        let method = passed.then(|| case_of(&whole)).flatten();
        let method = method.map(str::to_string);
        let mut is = false;
        for name in std::iter::once(whole).chain(method).filter(|_| passed) {
            if let Some(passed) = skipped.get_mut(&(at, name)) {
                (*passed, is) = (true, true);
            }
        }
        out.push(is);
    }
    for (out, &(at, name, _, skip)) in out.iter_mut().zip(&all) {
        *out |= skip && skipped[&(at, one_name(name))];
    }
    out
}

/// Whether a directory beside the project has a file of a path, too.
pub(crate) fn beside(root: Option<&Path>) -> impl Fn(&str) -> bool {
    let outside = outside::Outside::of_command(root, None);
    move |file| outside.is_beside(file)
}

/// The passes and skips that are in doubt. Of each result, it is given whether
/// it passed, its file, its path (the suites and the name) and whether [`both`]
/// has it. What passed below a path with a skip and a pass counts as that path
/// does. `whole` are the paths of the suites that were skipped with all that is
/// in them: of a pass below one, it says how many titles lead there.
pub(crate) fn in_doubt(
    results: Vec<(bool, &str, Vec<String>, bool)>,
    whole: &HashSet<(String, Vec<String>)>,
) -> Vec<Option<Vec<usize>>> {
    let both = results.iter().filter(|r| r.3);
    let both: HashSet<_> = both.map(|r| (r.1.to_string(), r.2.clone())).collect();
    let is_any = !both.is_empty() || !whole.is_empty();
    let of = results.into_iter().map(|(passed, file, path, is_both)| {
        let above = 1..if is_any { path.len() } else { 1 };
        let above = above.map(|n| (file.to_string(), path[..n].to_vec()));
        if is_both || passed && above.clone().any(|p| both.contains(&p)) {
            return Some(Vec::new());
        }
        let depths = above.filter(|p| whole.contains(p)).map(|p| p.1.len());
        let depths: Vec<usize> = depths.collect();
        (passed && !depths.is_empty()).then_some(depths)
    });
    of.collect()
}

/// `refunds()` and `refunds` are one name: Gradle writes the first for a
/// method, and the second where a title says so.
fn one_name(name: &str) -> String {
    let mut name = squeeze(name);
    if name.ends_with("()") {
        name.truncate(name.len() - 2);
    }
    name
}

/// The method that a name with something in brackets can be a case of. JUnit
/// writes the types of an overload, `refunds(int)[1]`: that is another method
/// than `refunds()`.
fn case_of(name: &str) -> Option<&str> {
    let end = name.find(['(', '['])?;
    let is_type =
        |t: &str| t.trim().starts_with(char::is_alphabetic) && !t.contains([' ', ':', '"']);
    let typed = name[end..].strip_prefix('(').and_then(|rest| {
        let (types, case) = rest.split_once(")[")?;
        case.strip_suffix(']')?.parse::<u32>().ok()?;
        Some(types.split(", ").all(is_type))
    });
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_');
    (typed != Some(true) && name.ends_with([')', ']']) && word(&name[..end])).then(|| &name[..end])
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
    notes: subtests::Notes,
    /// Tests whose titles are not known, where a result that no call of the
    /// project explains says that something was skipped.
    unread: BTreeSet<usize>,
    /// Tests of scripts without a result whose whole title the source does not
    /// tell. Known only of results that are read for their skips.
    untitled: BTreeSet<usize>,
    /// The tests that would have passed by results that were left out: these
    /// name no file, and the runner starts outside of the project.
    nameless: BTreeSet<usize>,
    /// Those whose results can be of a member with the same test file.
    beside: BTreeSet<usize>,
    /// Tests that failed, and passed when the runner ran them again.
    flaky: BTreeSet<usize>,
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

    /// Whether `test` failed and passed when the runner ran it again.
    pub(crate) fn is_flaky(&self, test: &TestCase) -> bool {
        !self.flaky.is_empty()
            && self
                .index
                .get(&(test.file.clone(), test.line, test.name.clone()))
                .is_some_and(|i| self.flaky.contains(i))
    }

    /// Whether a pass was left out that has the name of `test` and no file, of
    /// a run that starts outside of the project.
    pub(crate) fn is_nameless(&self, test: &TestCase) -> bool {
        self.has(&self.nameless, test)
    }

    /// Whether the results of `test` can be those of another member: a file of
    /// this path is there too, and where the runner starts is not known.
    pub(crate) fn may_be_beside(&self, test: &TestCase) -> bool {
        self.has(&self.beside, test)
    }

    fn has(&self, some: &BTreeSet<usize>, test: &TestCase) -> bool {
        !some.is_empty()
            && self
                .index
                .get(&(test.file.clone(), test.line, test.name.clone()))
                .is_some_and(|i| some.contains(i))
    }

    /// Whether `test` can be one that was skipped, for all that is known of
    /// its title.
    fn is_unread(&self, test: &TestCase) -> bool {
        self.index
            .get(&(test.file.clone(), test.line, test.name.clone()))
            .is_some_and(|i| self.unread.contains(i))
    }

    /// Whether the title of `test`, which has no result, is not known.
    fn is_untitled(&self, test: &TestCase) -> bool {
        let at = (test.file.clone(), test.line, test.name.clone());
        test.name.contains(|c: char| c == '\\' || c.is_control())
            || (self.index.get(&at)).is_none_or(|i| self.untitled.contains(i))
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

impl Matches {
    /// What the results leave open of the row that a tag gives to `spec`.
    pub(crate) fn note(&self, test: &TestCase, spec: &RequirementSpec) -> Option<&String> {
        let key = (test.file.clone(), test.line, test.name.clone());
        let i = self.index.get(&key).filter(|_| !self.notes.is_empty())?;
        let ids = crate::matcher::only_tags(test, spec)?;
        let mut ids = ids.into_iter();
        ids.find_map(|id| self.notes.get(&(*i, id.to_ascii_lowercase())))
    }
}

/// Whether a line of `unittest -v` or `minitest -v` shows that `test` passed
/// for `spec`. It says nothing of the subtest that a tag is about, unless a
/// function starts that which cannot skip it: then the call is what ran.
pub(crate) fn is_shown(
    can: &CanSkip,
    focuses: &[Focus],
    tests: &[TestCase],
    test: &TestCase,
    spec: &RequirementSpec,
) -> bool {
    let runs = |f: &Focus| matches!(&f.row, crate::analyzer::subtests::Row::Handed(of) if !of.may_skip || of.perhaps);
    can.shown(test) && of_requirement(focuses, tests, test, spec).all(runs)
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
/// whether something that one of them runs can fail it.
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

/// `#[ignore]` leaves a test out of a plain run, and `--ignored` or
/// `--include-ignored` runs it: one that the results have as run is skipped in
/// this run no more than any other.
pub(crate) fn let_ignored_run(
    root: &Path,
    command: Option<&str>,
    obs: &ObservedTests,
    tests: &mut [TestCase],
    findings: &mut Vec<Finding>,
) {
    let last = |name: &str| name.rsplit("::").next().unwrap_or(name).to_string();
    let ignored = |t: &TestCase| t.skipped && language(t) == Some(Language::Rust);
    if !tests.iter().any(ignored) {
        return;
    }
    let ran: HashSet<String> = (obs.passed.iter().chain(&obs.failed))
        .map(|n| last(n))
        .collect();
    if !tests.iter().any(|t| ignored(t) && ran.contains(&t.name)) {
        return;
    }
    let matches = match_results_about(Some(root), command, obs, tests, &[]);
    for t in tests.iter_mut().filter(|t| ignored(t)) {
        if !matches!(matches.of(t), Observation::Passed | Observation::Failed) {
            continue;
        }
        t.skipped = false;
        findings.retain(|f| {
            f.kind != FindingKind::SkippedTest
                || (&f.file, f.line, &f.symbol) != (&t.file, t.line, &t.name)
        });
    }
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
const SEVERAL_CLASSES: &str = "several classes or modules of the project can have made its result. Give the test or its class a name of its own, or have the runner print the file and the class of each test (`pytest -v` from the root of the repository, `--junitxml`)";
const SEVERAL_FILES: &str = "the path in its result can be of several files of the project. Run the tests of each package by a command of its own that starts in its directory (`cd svc && pytest -v`), or have the paths start at the root of the repository";
const SEVERAL_PACKAGES: &str = "its result does not say of which package it is, and another one has a test of this name. Use `go test -json`, or a report that has the whole path of each package";
const NOT_DECLARED: &str = "no `mod` declaration that CodeProof can read leads to its file, so the result can be of another one. Declare the module by a plain `mod` outside a macro, or put the test in a file that is";
const OTHER_CRATE: &str = "several files of the project can have a test of this module path. Keep what cargo prints about each binary (`Running …`, on stderr) beside the results, or give the test a name of its own";
const ONLY_AS_SUITE: &str = "the report shows it only as the suite of its subtests, which does not tell whether it was skipped or is marked `todo` itself. Use node's `tap` reporter";
const A_SUITE: &str = "a suite of the project can have its title, and the result can be that of the suite. Give the test a title of its own";
const SKIPPED_TOO: &str = "the results have a skip and a pass under its name, and do not tell which of the two is its own. Give the test and the cases beside it names of their own, or, if the other is of another file or project, use results that name the file of each test (`pytest -v` with its header, `--junitxml`, `go test -json`, a reporter that prints the file; of node, a results file for each run, `--test-reporter=junit --test-reporter-destination=a.xml`) and run each project's tests by a command of its own";
const SUITE_SKIPPED: &str = "a suite with the titles that are around it was skipped as a whole, which does not say what is in it, and the source does not show that this test is not. Give one of the two suites a title of its own, or put the skip on each test in it";
const OUTSIDE_FILE: &str = "the command runs tests outside of this project, too, and the path in its result can be that of a file there. Run the tests of this project by a command of their own that starts in its directory and is given no other one, with a results file of their own";
const OUTSIDE_NAME: &str = "the command starts the runner outside of this project or gives it files that are none of its own, and its result names no file, so it can be that of a test there. Start the runner in the directory of this project, and give it only the tests of the project";
const OTHER_FILE: &str = "its result names no file, and a test of another file can have its title";
const UNNAMED_CASES: &str = "the report calls its cases `[1] …` or `repetition 1 of …` without the name of the test, and does not have as many that passed as the class has such tests, with those that it inherits. Put `{displayName}` in the name of the cases (`junit.jupiter.params.displayname.default`, `@RepeatedTest(value = 3, name = \"{displayName} {currentRepetition}\")`)";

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

/// Why a result of `test` can be one of `other`: the title of one of them is
/// put together when it runs, its own (`itself`) or that of the other.
fn computed_like(test: &TestCase, other: &TestCase, itself: bool) -> String {
    let (line, file) = (other.line, &other.file);
    let of = match *file == test.file {
        true => "the two",
        false => "the two files",
    };
    if itself {
        return format!(
            "its title is put together when it runs and can be that of the test in line {line} of {file}, and the result does not tell which of {of} it is of. Write its title out, or give it a suite of its own"
        );
    }
    format!(
        "the title of the test in line {line} of {file} is put together when it runs and can be the same, and the result does not tell which of {of} it is of. Give the test a title or a suite of its own"
    )
}

/// For each of these calls, whether it is a test whose result shows that it
/// passed: `passes` are what [`match_results_about`] found so. A result that
/// is called like the call is of it whatever else can have such a title, as
/// long as nothing else is known that has it too, and no result of that name
/// is a skip or a failure. Others that have it are a call of the project,
/// `all`, a test in another language, and one in a loop. A result that names
/// another test file, or a file in another language, is none of the call.
pub(crate) fn calls_that_passed(
    root: &Path,
    command: Option<&str>,
    obs: &ObservedTests,
    calls: &[(&TestCase, &crate::analyzer::TitledCall, bool)],
    all: &[crate::analyzer::TitledCall],
    tests: &[TestCase],
) -> Vec<bool> {
    let language = |file: &str| Language::from_path(Path::new(file));
    let kin = |file: &str| match language(file) {
        l if is_script(l) => "script".to_string(),
        l => format!("{l:?}"),
    };
    let stem = |file: &str| {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        format!("{}.*", name.split('.').next().unwrap_or(name))
    };
    let files = calls.iter().map(|(t, ..)| t.file.as_str());
    let files = files.chain(tests.iter().map(|t| t.file.as_str()));
    let outside = outside::Outside::new(Some(root), command, obs, files);
    let plain = |s: &str| squeeze(s).replace(" > ", " ").replace(" \u{203a} ", " ");
    let lengths = calls.iter().map(|(t, ..)| plain(&t.name).len()).collect();
    let mut against = HashSet::new();
    // By their names, the file and the suites of passes, if they are told.
    let mut passed: HashMap<String, BTreeSet<(String, String)>> = HashMap::new();
    for r in &all_results(obs) {
        let name = plain(r.name);
        if r.outcome != Outcome::Passed || r.both.is_some() {
            let keys = keys(&name, &lengths);
            against.extend(keys.iter().map(str::to_string));
            continue;
        }
        let whose = outside.whose(r.file, (r.within, r.suites), false);
        if !matches!(
            whose,
            Some(outside::Whose::Others | outside::Whose::Nameless)
        ) {
            let said = JsResult::new(r);
            let file = match (said.file, outside.own_or_like(said.file)) {
                ("", _) => String::new(),
                // A build can have moved it.
                (moved, None) => stem(moved),
                (_, Some(own)) if Language::is_test_file(Path::new(&own)) => own,
                // That of the wrapper, which calls `it` for the call.
                (_, Some(own)) => kin(&own),
            };
            let of = match said.class.is_empty() {
                true => said.said,
                false => said.class,
            };
            let of = plain(&of.replace(BETWEEN, " "));
            passed.entry(name).or_default().insert((file, of));
        }
    }
    let mut same: HashMap<&str, Vec<&crate::analyzer::TitledCall>> = HashMap::new();
    for c in all {
        same.entry(&c.title).or_default().push(c);
    }
    let mut spoken: HashMap<&str, BTreeSet<String>> = HashMap::new();
    for t in tests {
        spoken.entry(&t.name).or_default().insert(kin(&t.file));
    }
    let project = Project::new(Some(root), tests);
    let one = |(test, call, passes): &(&TestCase, &crate::analyzer::TitledCall, bool)| {
        let (title, suites) = (plain(&call.title), plain(&call.suites.join(" ")));
        let kin = kin(&test.file);
        let files = [&test.file, "", &kin, &stem(&test.file)];
        let in_file = |file: &str, name: &str, suites: &str| {
            let at = (file.to_string(), suites.to_string());
            passed.get(name).is_some_and(|of| of.contains(&at))
        };
        let is = |suites: &str| files.iter().any(|f| in_file(f, &title, suites));
        let joined = passed.get(&format!("{suites} {title}"));
        let joined = joined.is_some_and(|of| of.iter().any(|(f, _)| files.contains(&&**f)));
        let told = !suites.is_empty() && (is(&suites) || joined);
        let others = same.get(&*call.title).into_iter().flatten();
        let others = others.filter(|c| !told || c.suites == call.suites).count();
        let sure = in_file(&test.file, &title, &suites) || in_file(&test.file, &title, "");
        let spoken = spoken.get(&*call.title);
        let foreign = !sure && spoken.is_some_and(|of| of.iter().any(|k| *k != kin));
        let can_loop = || {
            let around = told.then_some(&call.suites[..]);
            // The call itself: `it.prop([a])("pays", …)`.
            let is_out = |m: &titles::Made| match *m.file == *test.file {
                true => m.line == call.line,
                false => sure,
            };
            let titles = project.titles().filter(|_| is_script(language(&test.file)));
            titles.is_some_and(|t| t.can_loop(&call.title, around, is_out))
        };
        can_print(&obs.formats, language(&test.file))
            && !against.contains(&title)
            && others < 1 + usize::from(call.is_test)
            && !foreign
            && (*passes || told || is(""))
            && !can_loop()
    };
    calls.iter().map(one).collect()
}

/// The Ruby tests in one of the suites `of`, of a file, that passed as the
/// results say, each on its own or with those of which it is one. What declares such a suite can put words before its title or
/// leave one out (`path "/a"`, `post "Pays"`: `/a post pays`), so the most of
/// the words around a test and in its title tell whose a result is. All around the tests is in
/// their scopes; `of` and what is in `known` has to be there.
pub(crate) fn ruby_tests_that_passed<'t>(
    obs: &ObservedTests,
    placed: &'t [TestCase],
    known: &[TestCase],
    of: &BTreeSet<(&str, &str)>,
) -> Vec<Vec<&'t TestCase>> {
    let words = |s: &str| format!(" {} ", squeeze(s));
    let count = |s: &str| s.split_whitespace().count();
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    // The titles around each, how many words they have, and whether they have
    // to be there.
    let mut around: HashMap<usize, Vec<(String, usize, bool)>> = HashMap::new();
    for (i, t) in placed.iter().enumerate() {
        if language(t) == Some(Language::Ruby) {
            by_title.entry(words(&t.name)).or_default().push(i);
            let scope = t.scope.iter().map(|s| {
                let must = known[i].scope.contains(s) || of.contains(&(&t.file, s));
                (words(s), count(s), must)
            });
            around.insert(i, scope.collect());
        }
    }
    // The results that each of them has. One that is there twice is of a second
    // run, as far as anybody can tell.
    let mut out: BTreeMap<Vec<usize>, BTreeSet<String>> = BTreeMap::new();
    if by_title.is_empty() {
        return Vec::new();
    }
    for r in &all_results(obs) {
        if r.outcome != Outcome::Passed || r.both.is_some() {
            continue;
        }
        let whole = [r.suites, &[r.name.to_string()]].concat().join(" ");
        let whole = words(&whole);
        let ends = whole.match_indices(' ').map(|(i, _)| &whole[i..]);
        let file = r.file.trim_start_matches("./");
        // How many words of it are there, in their order; `None` where a
        // title is not that has to be.
        let fit = |i: usize, before: &str, words_in_title: usize| {
            let t = &placed[i];
            if !(file.is_empty() || file == t.file) {
                return None;
            }
            // The title itself can have words of a suite.
            let (mut rest, mut found) = (before, words_in_title);
            for (s, n, must) in &around[&i] {
                match rest.find(&**s) {
                    Some(at) => {
                        // The blank behind it is the one before the next.
                        rest = &rest[at + s.len() - 1..];
                        found += n;
                    }
                    None if *must => return None,
                    None => {}
                }
            }
            Some((found, i))
        };
        let fits = ends.flat_map(|end| {
            let before = &whole[..whole.len() - end.len() + 1];
            let n = count(end);
            let of = by_title.get(end).into_iter().flatten();
            of.filter_map(move |i| fit(*i, before, n))
        });
        let fits: Vec<(usize, usize)> = fits.collect();
        let most = fits.iter().map(|(n, _)| *n).max();
        let best = fits.iter().filter(|(n, _)| Some(*n) == most);
        let best: BTreeSet<usize> = best.map(|(_, i)| *i).collect();
        if !best.is_empty() {
            let of = out.entry(best.into_iter().collect()).or_default();
            of.insert(whole);
        }
    }
    let mut of = Vec::new();
    for (which, results) in out {
        let which: Vec<&TestCase> = which.into_iter().map(|i| &placed[i]).collect();
        // As many as there are: each has one.
        match results.len() >= which.len() {
            true => of.extend(which.into_iter().map(|t| vec![t])),
            false => of.push(which),
        }
    }
    of
}

/// Whether the results name tests in the language of `file`.
pub(crate) fn names_tests(obs: &ObservedTests, file: &str) -> bool {
    can_print(&obs.formats, Language::from_path(Path::new(file))) && !all_results(obs).is_empty()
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
    let _asked = ask_once(root);
    let all = (tests, focuses, read_for);
    let (mut out, left_out) = match_all(root, command, obs, all, true);
    if left_out {
        // Whose they would be, had they started here.
        let (with, _) = match_all(root, command, obs, all, false);
        let is_new = |i: &usize| {
            let said = |m: &Matches| m.by_test[*i];
            said(&out) == Observation::NotObserved && said(&with) != Observation::NotObserved
        };
        out.nameless = (0..tests.len()).filter(is_new).collect();
    }
    out
}

/// The matches, and whether passes were left out that name no file, of a run
/// that starts outside of the project. These are kept unless it is `strict`.
fn match_all(
    root: Option<&Path>,
    command: Option<&str>,
    obs: &ObservedTests,
    (tests, focuses, read_for): (&[TestCase], &[Focus], ReadFor),
    strict: bool,
) -> (Matches, bool) {
    let for_skips = read_for != ReadFor::Results;
    let langs: Vec<Option<Language>> = tests
        .iter()
        .map(|t| Language::from_path(Path::new(&t.file)))
        .collect();
    let project = Project::new(root, tests);
    let obs = &*with_suites(obs, &project);
    let mut seen = all_results(obs);
    seen.extend(tests_of_subtests(&project, obs, tests, &langs));
    let files = tests.iter().map(|t| t.file.as_str());
    let outside = std::rc::Rc::new(outside::Outside::new(root, command, obs, files));
    let python = langs.contains(&Some(Language::Python));
    let named = langs.iter().any(|l| outside::has_whole_classes(*l));
    // Cargo and Go name the crate or the package, and another member can have
    // one of that name.
    let native = [("libtest", Language::Rust), ("go-test", Language::Go)];
    let native: Vec<Language> = { native.into_iter() }
        .filter(|(f, _)| obs.formats.iter().any(|of| of == f))
        .map(|(_, lang)| lang)
        .collect();
    let of_package = |r: &Seen<'_>| {
        let name = r.within.first().filter(|_| has_place(r, &langs))?;
        native.iter().find_map(|l| outside.of_package(name, *l))
    };
    // Those of another member, and passes that can be: see [`outside`].
    let mut nameless = false;
    let mut whose = Vec::new();
    seen.retain(|r| {
        let of = of_package(r).or_else(|| outside.whose(r.file, (r.within, r.suites), python));
        let keeps = match of {
            Some(outside::Whose::Others) => false,
            Some(outside::Whose::Nameless) => {
                let of_class = named && !r.within.is_empty();
                let passed = strict && r.outcome == Outcome::Passed;
                let drop = passed && !of_class && !has_place(r, &langs);
                nameless |= drop;
                !drop
            }
            _ => true,
        };
        if keeps {
            whose.push(of);
        }
        keeps
    });
    count_passes(obs, &outside, &seen, &mut whose);
    let places = outside.clone();
    let tree = Tree::new(project, command, (obs, outside), &seen, tests, &langs);
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_line: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut patterns: Vec<(usize, Vec<String>)> = Vec::new();
    // Those in JavaScript, which are looked up by their calls first.
    let mut titled: HashMap<String, Vec<usize>> = HashMap::new();
    let mut titles: Vec<(usize, Vec<String>)> = Vec::new();
    // Those in Rust, by their whole paths: `tests::works` is in many files.
    let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
    let mut in_go: HashMap<String, InPackages> = HashMap::new();
    for (i, t) in tests.iter().enumerate() {
        if langs[i] == Some(Language::Rust) {
            for path in rust_names(t, &tree.crates[i]) {
                by_path.entry(path).or_default().push(i);
            }
            continue;
        }
        let (by_name, patterns) = if is_script(langs[i]) {
            (&mut titled, &mut titles)
        } else {
            by_line.entry(t.line).or_default().push(i);
            (&mut by_name, &mut patterns)
        };
        let mut names = vec![squeeze(&t.name)];
        names.extend(t.titles.iter().map(|s| squeeze(s)));
        names.extend(t.reported_as.iter().map(|s| squeeze(s)));
        let names: BTreeSet<String> = names.into_iter().collect();
        if langs[i] == Some(Language::Go) {
            let places = tree.go_places(&t.file);
            for n in names {
                in_go.entry(n).or_default().add(i, &places);
            }
            continue;
        }
        for n in names {
            by_name.entry(n).or_default().push(i);
        }
        if let Some(p) = title_pattern(t) {
            patterns.push((i, p));
        }
    }
    let placed = Placed::new(tests, &langs, by_name.iter(), &tree);
    // Only parts as long as some test's name are looked up: a title of ten
    // thousand words has as many.
    let names = [&by_name, &titled].map(|m| m.keys());
    let names = names.into_iter().flatten().chain(in_go.keys());
    let lengths: HashSet<usize> = names.map(String::len).collect();
    let like = |patterns: &[(usize, Vec<String>)], name: &str| -> BTreeSet<usize> {
        let name = squeeze(name);
        let fits = |(i, p): &&(usize, Vec<String>)| {
            // RSpec writes the groups before the title.
            fits_pattern(&name, p)
                || (langs[*i] == Some(Language::Ruby)
                    && name.contains(&p[0])
                    && ends(&name).any(|end| fits_pattern(end, p)))
        };
        patterns.iter().filter(fits).map(|(i, _)| *i).collect()
    };
    // The names of the skipped tests that no call explains.
    let unknown = std::cell::RefCell::new(BTreeSet::new());
    let by_scripts = |r: &Seen<'_>| -> Fit {
        if titled.is_empty() || !can_print(&obs.formats, Some(Language::JavaScript)) {
            return Fit::default();
        }
        let said = JsResult::new(r);
        let made = tree.made_by(&said);
        // TAP has a suite like a test with subtests, but for its `type`, and
        // node's JUnit report has one without tests like a test.
        let in_report = r.within == ["test"];
        let a_suite = || {
            r.outcome == Outcome::Passed
                && tree.titles().is_some_and(|t| {
                    let is = !in_report && tree.around.contains(&subtests::path_of(r));
                    let empty = in_report || tree.untyped;
                    is && t.is_suite(&said.name) || empty && t.can_be_empty(&said.name, r.suites)
                })
        };
        if let Some(fit) = made.as_ref().filter(|f| !f.tests.is_empty()) {
            let mut fit = fit.clone();
            if fit.weak.is_none() && a_suite() {
                fit.weak = Some(A_SUITE);
            }
            return fit;
        }
        let keys = keys(r.name, &lengths);
        let of = keys.iter().filter_map(|k| titled.get(k)).flatten();
        let mut candidates: BTreeSet<usize> = of.copied().collect();
        if candidates.is_empty() {
            candidates = like(&titles, r.name);
        }
        let mut fit = best(r, &candidates, tests, &langs, &tree);
        // Another call made it: a test of its name only learns that.
        if made.is_some() {
            let other = fit.weak == Some(OTHER_SUITE) && r.outcome == Outcome::Passed;
            return match other {
                true => fit,
                false => Fit {
                    explained: true,
                    ..Fit::default()
                },
            };
        }
        if for_skips && fit.tests.is_empty() && r.outcome == Outcome::Ignored {
            unknown.borrow_mut().insert(squeeze(r.name));
        }
        fit.guess = true;
        if fit.weak.is_none() {
            fit.weak = tree.other_maker(&said, &fit.tests);
        }
        // A `describe` that was skipped, in other suites than the test.
        let a_skipped_suite = || {
            let is_there = |&t: &usize| {
                let scope = tests[t].scope.iter().map(|s| squeeze(s));
                scope.eq(r.suites.iter().map(|s| squeeze(s)))
            };
            for_skips
                && r.outcome == Outcome::Ignored
                && !fit.tests.iter().any(is_there)
                && tree.titles().is_some_and(|t| t.is_suite(&said.name))
        };
        if fit.weak.is_none() && !fit.tests.is_empty() && (a_suite() || a_skipped_suite()) {
            fit.weak = Some(A_SUITE);
        }
        fit
    };
    // Which tests each result fits.
    let fits: Vec<Fit> = seen
        .iter()
        .map(|r| {
            if let Some(t) = r.of {
                return Fit {
                    tests: [t].into(),
                    ..Fit::default()
                };
            }
            if is_subtest(r) && r.line.is_some() {
                return Fit {
                    explained: true,
                    ..Fit::default()
                };
            }
            let keys = keys(r.name, &lengths);
            let in_class = tree.of_classes(r, &keys, &placed, tests);
            let is_other = in_class.as_ref().is_some_and(|(fit, _)| fit.explained);
            let mut candidates: BTreeSet<usize> = BTreeSet::new();
            for key in keys.iter() {
                let all = placed.left.get(key).map_or(&[][..], Vec::as_slice);
                candidates.extend(all);
                candidates.extend(in_go.get(key).into_iter().flat_map(|g| g.of(r, &tree)));
            }
            if let Some(line) = r.line {
                candidates.extend(by_line.get(&line).into_iter().flatten());
            }
            if !by_path.is_empty() {
                let of = paths_said(r).into_iter();
                candidates.extend(of.filter_map(|p| by_path.get(&p)).flatten());
            }
            if candidates.is_empty() && in_class.is_none() && !patterns.is_empty() {
                candidates = like(&patterns, r.name);
            }
            candidates.retain(|&i| can_print(&obs.formats, langs[i]));
            let other = best(r, &candidates, tests, &langs, &tree);
            let fit = match in_class {
                None => other,
                Some((fit, _)) if other.tests.is_empty() => fit,
                // A class that nothing declares is a guess, and one that has
                // no such test in the list says nothing about other languages.
                Some((_, Named::Made)) => other,
                Some((fit, Named::Declared)) if !fit.tests.is_empty() => fit,
                Some((fit, _)) if fit.tests.is_empty() => other,
                Some((fit, _)) => fit.or(other),
            };
            let script = by_scripts(r);
            let explained = script.explained || is_other;
            let one = match (script.tests.is_empty(), fit.tests.is_empty()) {
                (true, _) => fit,
                (_, true) => script,
                // Output that does not tell the language.
                _ if script.weak.is_some() && fit.weak.is_none() => fit,
                _ if script.weak.is_none() && fit.weak.is_some() => script,
                _ => fit.or(script),
            };
            Fit { explained, ..one }
        })
        .collect();
    let unexplained = seen.iter().zip(&fits);
    let unexplained = unexplained.filter(|(_, f)| f.tests.is_empty() && !f.explained && !for_skips);
    let unexplained: Vec<&Seen<'_>> = unexplained.map(|(r, _)| r).collect();
    let unexplained = unread::Unread::new(unexplained, tests, &obs.formats);

    let mut own: Vec<Own> = vec![Own::default(); tests.len()];
    let mut shared: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (
        r,
        Fit {
            tests: fit,
            weak,
            heir,
            guess,
            ..
        },
    ) in fits.into_iter().enumerate()
    {
        let mut fit: Vec<usize> = fit.into_iter().collect();
        let doubt = seen[r].both.and_then(|depths| match depths {
            [] => Some(SKIPPED_TOO),
            _ => tree.in_a_skipped(&seen[r], depths),
        });
        let doubt = doubt.or_else(|| tree.doubt(&whose[r], &seen[r], &fit, tests, &langs));
        if let Some(why) = doubt {
            for t in fit {
                own[t].weak.push(r);
                own[t].against = Some(why);
            }
            continue;
        }
        fit = of_overload(fit, seen[r].name, tests, &langs);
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
            [t] => {
                own[t].sure.push(r);
                if guess {
                    own[t].guessed.insert(r);
                }
            }
            // One of them, and something that is not in the list.
            _ if matches!(weak, Some(OTHER_FILE | A_SUITE)) => {
                for t in fit {
                    own[t].weak.push(r);
                    own[t].against = weak;
                }
            }
            _ => shared.entry(fit).or_default().push(r),
        }
    }
    skipped_subtests(&seen, tests, &langs, &tree, &mut own);
    for ((o, script), test) in own.iter_mut().zip(&tree.scripts).zip(tests) {
        o.leave_out_guesses(&seen);
        o.leave_out_other_names(&seen, test);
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
    // One that ran shows only by its subtests in node's JUnit report, and in
    // what `spec` prints.
    let live = as_suites(&tree, obs, tests, shared.keys().flatten().copied());
    let squeezed: Vec<String> = match shared.is_empty() {
        true => Vec::new(),
        false => tests.iter().map(|t| squeeze(&t.name)).collect(),
    };
    for (members, rs) in &shared {
        let said = of_several(members, rs, &seen, tests, &tree);
        // The skip can be that of a test in a suite that was skipped as a
        // whole, which is not listed: then it is that of another member.
        let Some(said) = said.or(for_skips.then_some(Observation::Ambiguous)) else {
            continue;
        };
        for &t in members {
            // One with results of its own needs no others.
            let alone = own[t].is_empty() || for_skips && own[t].is_doubtful();
            if alone && !tests[t].skipped {
                let said = match said {
                    Observation::Ignored if live.contains(&t) => {
                        why.entry(t).or_insert_with(|| ONLY_AS_SUITE.to_string());
                        Observation::Ambiguous
                    }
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
                // Said once: a list of members can be long, and be there for
                // each of many results.
                if by_test[t] != Observation::Ambiguous || why.contains_key(&t) {
                    continue;
                }
                // One of another name is not found by the name of this one.
                let is_open = |i: usize| tree.titles().is_some_and(|t| t.is_computed(i));
                let mut others = members.iter().filter(|&&m| {
                    is_script(langs[t]) && is_script(langs[m]) && squeezed[m] != squeezed[t]
                });
                let first = others.clone().next();
                let other = others.find(|&&m| is_open(m)).or(first);
                if let Some(&m) = other {
                    let itself = is_open(t) && !is_open(m);
                    why.insert(t, computed_like(&tests[t], &tests[m], itself));
                }
            }
        }
    }
    // Which of several tests a line is of does not matter for a subtest that
    // was skipped in each of them.
    if for_skips {
        let all = by_test.iter().enumerate();
        unsure.extend(all.filter_map(|(i, s)| (*s == Observation::Ambiguous).then_some(i)));
    }
    let (unnamed, of) = unnamed_invocations(obs, tests, &langs, &tree, &mut by_test);
    for t in unnamed {
        why.entry(t).or_insert_with(|| UNNAMED_CASES.to_string());
    }
    let missing: Vec<usize> = (0..tests.len())
        .filter(|i| by_test[*i] == Observation::NotObserved && !tests[*i].skipped)
        .filter(|i| !for_skips && !why.contains_key(i))
        .collect();
    let scripts = missing.iter().copied().filter(|&i| is_script(langs[i]));
    for i in as_suites(&tree, obs, tests, scripts) {
        by_test[i] = Observation::Ambiguous;
        why.insert(i, ONLY_AS_SUITE.to_string());
        unsure.insert(i);
    }
    for i in missing {
        let t = &tests[i];
        if why.contains_key(&i) {
            continue;
        }
        if let Some(because) = unexplained.why(i, t, langs[i], &tree) {
            by_test[i] = Observation::Ambiguous;
            why.insert(i, because);
        }
    }
    let is_flaky = |&&r: &&usize| {
        let of = (seen[r].name.to_string(), seen[r].within.to_vec());
        obs.hints.flaky.contains(&of)
    };
    let flaky = own
        .iter()
        .enumerate()
        .filter(|_| !obs.hints.flaky.is_empty());
    let flaky = flaky.filter(|(_, o)| o.sure.iter().chain(&o.heirs).any(|r| is_flaky(&r)));
    let flaky = flaky.map(|(i, _)| i).collect();
    let (about, notes) = if focuses.is_empty() {
        Default::default()
    } else {
        // What several tests share is of each of them here.
        for (members, rs) in &shared {
            for &t in members {
                own[t].weak.extend(rs);
            }
        }
        let mut at: HashMap<Place<'_>, Vec<usize>> = HashMap::new();
        for (i, r) in seen.iter().enumerate().filter(|_| !of.is_empty()) {
            // A repetition has no values.
            if r.name.starts_with('[') && case_number(r.name).is_some() {
                at.entry((r.file, r.within)).or_default().push(i);
            }
        }
        let results = subtests::Results {
            cases: Unnamed { of, at },
            seen: &seen,
            hollow: &hollow,
            paths,
            lists_all: obs.formats.iter().all(|f| f == "go-test" || f == "tap"),
            whole: read_for != ReadFor::Skips { whole: false },
            complete: obs.complete,
        };
        subtests::judge(focuses, &results, &own, tests, &langs)
    };
    // Where a result says that it is of this project, it is.
    let of_own = |r: &usize| matches!(whose[*r], Some(outside::Whose::Own(_)));
    let may_be_beside = |i: &usize| {
        let told = own[*i].sure.iter().chain(&own[*i].heirs).any(of_own);
        !told
            && by_test[*i] == Observation::Passed
            && langs[*i].is_some_and(|l| places.may_be_beside(&tests[*i], l))
    };
    let beside = match for_skips {
        true => BTreeSet::new(),
        false => (0..tests.len()).filter(may_be_beside).collect(),
    };
    let index = tests
        .iter()
        .enumerate()
        .map(|(i, t)| ((t.file.clone(), t.line, t.name.clone()), i))
        .collect();
    let is_untitled = |i: &usize| {
        for_skips
            && by_test[*i] == Observation::NotObserved
            && is_script(langs[*i])
            && tree.titles().is_none_or(|t| t.unwritten(*i).is_some())
    };
    let out = Matches {
        untitled: (0..tests.len()).filter(is_untitled).collect(),
        by_test,
        why,
        unsure,
        nameless: BTreeSet::new(),
        beside,
        flaky,
        index,
        about,
        notes,
        unread: {
            let names = unknown.borrow();
            let titles = tree.titles().filter(|_| !names.is_empty());
            titles.map_or_else(BTreeSet::new, |t| {
                t.unread(names.iter().map(String::as_str))
            })
        },
    };
    (out, nameless)
}

/// Where a file of the project and others outside can have a result, it is of
/// the project if more passed under its name than there are others, and none
/// did anything else.
fn count_passes(
    obs: &ObservedTests,
    outside: &outside::Outside,
    seen: &[Seen<'_>],
    whose: &mut [Option<outside::Whose>],
) {
    let is_unclear = |w: &Option<outside::Whose>| matches!(w, Some(outside::Whose::Unclear(_)));
    if !whose.iter().any(is_unclear) {
        return;
    }
    // Those of several runs or files can be one test, shown twice.
    let is_other = |r: &&Seen<'_>| r.outcome != Outcome::Passed;
    let others = seen.iter().filter(is_other);
    let others: HashSet<_> = others.map(|r| (r.file, r.within, r.name)).collect();
    for (r, w) in seen.iter().zip(whose) {
        let Some(outside::Whose::Unclear(doubt)) = w else {
            continue;
        };
        // The class that it is in, or else the function: a module is no class.
        let function = r.name.split("::").next().unwrap_or(r.name);
        let own = doubt.own.clone().unwrap_or_default();
        let module = Path::new(&own).file_stem().and_then(|m| m.to_str());
        let class = r.within.last().and_then(|w| w.rsplit('.').next());
        let class = class.filter(|c| Some(*c) != module);
        let name = class.unwrap_or(function).split('[').next();
        let name = name.unwrap_or_default();
        let at = r.within.first().map_or(r.file, String::as_str);
        let passed = obs.hints.passes.get(&format!("{at}::{}", r.name));
        let passed = passed.map_or(1, |n| *n as usize);
        let other = others.contains(&(r.file, r.within, r.name));
        if !other && outside.passed_here(doubt, name, passed) {
            *w = doubt.own.clone().map(outside::Whose::Own);
        }
    }
}

/// Whether output of these formats can have a test in `lang`: some are of
/// one runner.
fn can_print(formats: &[String], lang: Option<Language>) -> bool {
    let is = |f: &String| match f.as_str() {
        "libtest" => lang == Some(Language::Rust),
        "go-test" => lang == Some(Language::Go),
        "pytest" => lang == Some(Language::Python),
        _ => true,
    };
    formats.is_empty() || formats.iter().any(is)
}

/// Whether a result without a file says all the same where it is from: Cargo
/// names the crate, and Go the package.
fn has_place(r: &Seen<'_>, langs: &[Option<Language>]) -> bool {
    let native = |l: &Option<Language>| matches!(l, Some(Language::Rust | Language::Go));
    !r.within.is_empty() && r.within != ["test"] && langs.iter().any(native)
}

fn all_results(obs: &ObservedTests) -> Vec<Seen<'_>> {
    // A pass that another run has too, without a skip, is one all the same.
    let of_both = |r: &LocatedResult| {
        if obs.hints.both.is_empty() {
            return None;
        }
        let of = obs.hints.both.get(&LocatedResult {
            times: 1,
            ..r.clone()
        });
        let of = of.filter(|(n, _)| r.outcome != "passed" || *n >= r.times.max(1));
        of.map(|(_, depths)| &depths[..])
    };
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
            let both = of_both(&LocatedResult {
                name: name.to_string(),
                file: String::new(),
                outcome: word.to_string(),
                within: Vec::new(),
                suites: Vec::new(),
                line: None,
                times: times as u32,
            });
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
                both,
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
        both: of_both(r),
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
        .flat_map(|r| r.suites.iter().map(|s| s.trim_end()))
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
                (!titles.is_elsewhere(&name, own) && !titles.is_open(&name, own)).then_some(t)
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
            let Some(made) = made.get(name.trim_end()) else {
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
                    both: None,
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

/// The results with a space behind each suite in a list of node's that is called
/// like a file, `describe("Node.js")`, and is none: so it is not taken for the
/// file, and titles are compared without that space.
fn with_suites<'a>(obs: &'a ObservedTests, project: &Project<'_>) -> Cow<'a, ObservedTests> {
    let by_tap = obs.formats.iter().any(|f| f == "tap");
    let mut known: HashMap<String, bool> = HashMap::new();
    let mut is_suite = |s: &str| {
        let is = || project.is_suite(s);
        is_js_file(s) && *known.entry(s.to_string()).or_insert_with(is)
    };
    let mut mark = |r: &mut LocatedResult| {
        if by_tap && is_suite(&r.file) {
            r.within.insert(0, std::mem::take(&mut r.file));
        }
        let suites = r.within.iter_mut().chain(&mut r.suites);
        suites.filter(|s| is_suite(s)).for_each(|s| s.push(' '));
    };
    if !by_tap && !obs.located.iter().any(|r| r.within == ["test"]) {
        return Cow::Borrowed(obs);
    }
    let mut out = obs.clone();
    out.located.iter_mut().for_each(&mut mark);
    let both = std::mem::take(&mut out.hints.both).into_iter();
    out.hints.both = both.map(|(mut r, n)| (mark(&mut r), (r, n)).1).collect();
    Cow::Owned(out)
}

/// Which of the `missing` tests node's JUnit report can have as a suite with
/// their subtests, where that shows nothing: another test or a `describe` of
/// the project has the title.
fn as_suites(
    tree: &Tree<'_>,
    obs: &ObservedTests,
    tests: &[TestCase],
    missing: impl Iterator<Item = usize>,
) -> BTreeSet<usize> {
    // Each suite of the report, by its path, and what is in it.
    let mut suites: HashMap<Vec<String>, BTreeSet<String>> = HashMap::new();
    for r in obs.located.iter().filter(|r| r.within == ["test"]) {
        let path: Vec<String> = r.suites.iter().map(|s| squeeze(s)).collect();
        for i in 0..path.len() {
            let child = path.get(i + 1).cloned();
            let child = child.unwrap_or_else(|| squeeze(&r.name));
            let of = suites.entry(path[..=i].to_vec()).or_default();
            of.insert(child);
        }
    }
    let is = |&i: &usize| {
        let t = &tests[i];
        let path = t.scope.iter().chain([&t.name]).map(|s| squeeze(s));
        let Some(children) = suites.get(&path.collect::<Vec<_>>()) else {
            return false;
        };
        let texts = tree.texts.get(&t.file);
        let subtests = titles::subtests_in(texts.of(t));
        children.iter().any(|c| subtests.has(c))
    };
    if suites.is_empty() {
        return BTreeSet::new();
    }
    missing.filter(is).collect()
}

/// The language of a test, by its file.
fn language(t: &TestCase) -> Option<Language> {
    Language::from_path(std::path::Path::new(&t.file))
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
    /// Those of them that only the name speaks for: the source does not
    /// explain what the result says of its place.
    guessed: BTreeSet<usize>,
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

    /// Whether something speaks against each of them.
    fn is_doubtful(&self) -> bool {
        self.sure.is_empty() && self.heirs.is_empty()
    }

    /// A result that says exactly that the test was skipped is not made up
    /// for by a pass that says less.
    fn leave_out_guesses(&mut self, seen: &[Seen<'_>]) {
        let any = |guessed: bool, o: Outcome| {
            let of = self.sure.iter();
            of.filter(|r| self.guessed.contains(r) == guessed)
                .any(|&r| seen[r].outcome == o)
        };
        if !self.guessed.is_empty()
            && any(true, Outcome::Passed)
            && any(false, Outcome::Ignored)
            && !any(false, Outcome::Passed)
        {
            self.weak.append(&mut self.sure);
            self.against = Some(OTHER_SUITE);
        }
    }

    /// JUnit and xUnit report a test under the name that it declares for that,
    /// or under that of its method, and not under both: when one of the two
    /// was skipped and the other passed, the pass is that of a case.
    fn leave_out_other_names(&mut self, seen: &[Seen<'_>], test: &TestCase) {
        if test.titles.is_empty() {
            return;
        }
        // Whether a result has the title, `None` for that of a case.
        let titled = |name: &str| {
            let name = one_name(name);
            let is_title = test.titles.iter().any(|t| one_name(t) == name);
            (is_title || name == one_name(&test.name)).then_some(is_title)
        };
        let has = |title: bool, o: Outcome| {
            let all = self.sure.iter().chain(&self.weak);
            all.map(|&r| &seen[r])
                .any(|r| r.outcome == o && titled(r.name) == Some(title))
        };
        let other = |title: bool| {
            has(title, Outcome::Ignored)
                && !has(title, Outcome::Passed)
                && has(!title, Outcome::Passed)
        };
        if other(true) || other(false) {
            self.weak.append(&mut self.sure);
            self.against = Some(SKIPPED_TOO);
        }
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
        // It can be another test that failed.
        let outside = matches!(self.against, Some(OUTSIDE_FILE | OUTSIDE_NAME));
        if any(&self.weak, Outcome::Failed)
            || any(&self.weak, Outcome::Passed)
            || outside && !self.weak.is_empty()
        {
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
    tree: &Tree<'_>,
    own: &mut [Own],
) {
    let with_subtests = std::cell::OnceCell::new();
    for (r, line) in (0..seen.len()).filter_map(|r| {
        let line = seen[r].line.filter(|_| is_subtest(&seen[r]))?;
        Some((r, line))
    }) {
        let mut placed = false;
        let files = tree.meant(seen[r].file, false);
        let mut there: HashMap<&str, bool> = HashMap::new();
        for (i, t) in tests.iter().enumerate() {
            if langs[i] == Some(Language::Python)
                && (t.line..=t.end_line).contains(&line)
                && *there
                    .entry(&t.file)
                    .or_insert_with(|| tree.file(&t.file).is_some_and(|f| files.contains(&f)))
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

/// The paths that other results are in.
fn paths_around(seen: &[Seen<'_>]) -> HashSet<String> {
    let mut out = HashSet::new();
    for path in seen.iter().map(subtests::path_of) {
        for (i, _) in path.match_indices(subtests::SEP) {
            if !out.contains(&path[..i]) {
                out.insert(path[..i].to_string());
            }
        }
    }
    out
}

/// Which passes are of a test whose every subtest was skipped: Go's
/// `TestA/b` below `TestA`, and node's `b` within `a`.
fn hollow_passes(seen: &[Seen<'_>]) -> Vec<bool> {
    let of = seen.iter().map(|r| {
        let is_sure = r.outcome != Outcome::Ignored && r.both.is_none();
        (subtests::path_of(r), is_sure)
    });
    hollow(&of.collect::<Vec<_>>(), subtests::SEP)
}

/// Of each path, which has its parts between `sep`, whether there are some
/// below it and none of these did anything (`false`).
pub(crate) fn hollow(results: &[(String, bool)], sep: char) -> Vec<bool> {
    let above = |p: &str| -> Vec<usize> { p.match_indices(sep).map(|(i, _)| i).collect() };
    let mut has: BTreeSet<&str> = BTreeSet::new();
    for (p, _) in results {
        has.extend(above(p).into_iter().map(|i| &p[..i]));
    }
    let mut live: BTreeSet<&str> = BTreeSet::new();
    for (p, is_sure) in results {
        if *is_sure && !has.contains(p.as_str()) {
            live.extend(above(p).into_iter().map(|i| &p[..i]));
        }
    }
    results
        .iter()
        .map(|(p, _)| has.contains(p.as_str()) && !live.contains(p.as_str()))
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

/// `adds()` is no case of `adds(int)`, and `adds(int)[1]` is no other test:
/// of two methods of one name in a class, one has cases.
fn of_overload(
    fit: Vec<usize>,
    name: &str,
    tests: &[TestCase],
    langs: &[Option<Language>],
) -> Vec<usize> {
    let [first, .., _] = fit[..] else {
        return fit;
    };
    let is_case = name.ends_with(']');
    let same = |&t: &usize| {
        let (t, f) = (&tests[t], &tests[first]);
        (&t.name, &t.file, &t.scope) == (&f.name, &f.file, &f.scope)
    };
    if !matches!(langs[first], Some(Language::Java | Language::Kotlin))
        || !(is_case || name.ends_with("()"))
        || !fit.iter().all(same)
    {
        return fit;
    }
    let of = |&&t: &&usize| (tests[t].kind == TestKind::Parameterised) == is_case;
    let left: Vec<usize> = fit.iter().filter(of).copied().collect();
    if left.is_empty() { fit } else { left }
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

/// Gradle reports a case of a `@ParameterizedTest` as `[1] 5, 10`, and one of a
/// `@RepeatedTest` as `repetition 1 of 3`, with the class that ran and not its
/// method. That credits a test only by number: a report has as many first
/// cases that passed as the class has such tests, with those from the classes
/// that it extends and without those that it names as skipped. Two tasks that
/// run the same class write two reports, and what is missing in one is not
/// made up for by the other. A class that runs several times has a first case
/// each time: that says nothing where it has more than one such test. Returns
/// the tests of which that is all that is known, and where each has its cases.
fn unnamed_invocations<'a>(
    obs: &'a ObservedTests,
    tests: &[TestCase],
    langs: &[Option<Language>],
    tree: &Tree<'_>,
    by_test: &mut [Observation],
) -> (Vec<usize>, BTreeMap<usize, Vec<Place<'a>>>) {
    let mut places: BTreeMap<Place<'_>, bool> = BTreeMap::new();
    for r in &obs.located {
        if case_number(&r.name).is_some() {
            *places.entry((&r.file, &r.within)).or_default() |= r.outcome == "failed";
        }
    }
    let mut cases: BTreeMap<usize, Vec<Place<'_>>> = BTreeMap::new();
    if places.is_empty() {
        return (Vec::new(), cases);
    }
    let mut classes: BTreeMap<Place<'_>, Vec<usize>> = BTreeMap::new();
    let mut files: BTreeMap<&[String], BTreeSet<&str>> = BTreeMap::new();
    let mut plain: HashSet<(Place<'_>, &str)> = HashSet::new();
    for (i, t) in tests.iter().enumerate() {
        if !(t.file.ends_with(".java") || t.file.ends_with(".kt")) {
            continue;
        }
        let class = (t.file.as_str(), t.scope.as_slice());
        if t.kind != TestKind::Parameterised {
            plain.insert((class, &t.name));
        } else if !t.skipped {
            classes.entry(class).or_default().push(i);
            files.entry(&t.scope).or_default().insert(&t.file);
        }
    }
    // Those that the report itself says were skipped: `db(int)`, and whether
    // they have no parameters.
    let mut skipped: HashSet<(Place<'_>, &str, bool)> = HashSet::new();
    for r in &obs.located {
        let place = (r.file.as_str(), r.within.as_slice());
        if !matches!(r.outcome.as_str(), "passed" | "failed") && places.contains_key(&place) {
            let end = r.name.find('(').unwrap_or(r.name.len());
            skipped.insert((place, r.name[..end].trim(), r.name.ends_with("()")));
        }
    }
    // A class fits by its last name, or by none.
    let mut by_class: BTreeMap<&str, Vec<Place<'_>>> = BTreeMap::new();
    for &place in places.keys() {
        let last = class_parts(place.1).pop().unwrap_or_default();
        by_class.entry(last).or_default().push(place);
    }
    let mut own: BTreeMap<Place<'_>, Vec<Place<'_>>> = BTreeMap::new();
    for &(file, scope) in classes.keys() {
        let stem = file.rsplit('/').next().and_then(|n| n.strip_suffix(".kt"));
        let facade = stem.map(|s| format!("{s}Kt")).unwrap_or_default();
        let names: BTreeSet<&str> = [scope.last().map_or("", String::as_str), &facade, ""].into();
        for &(at, within) in names.iter().filter_map(|n| by_class.get(n)).flatten() {
            if class_fit(&class_parts(within), scope, file) > INHERITED
                && (at.is_empty() || tree.is_meant(at, file))
            {
                own.entry((at, within)).or_default().push((file, scope));
            }
        }
    }
    let mut said: BTreeMap<usize, Observation> = BTreeMap::new();
    for (&place, &failed) in &places {
        let (at, within) = place;
        let mut of = own.remove(&place).unwrap_or_default();
        // Without a file it can be the class of another source set.
        let mut known = !at.is_empty();
        known |= of.iter().all(|(_, s)| files[s].len() == 1);
        let mut again = of
            .iter()
            .any(|&(file, scope)| tree.runs_again(file, scope, langs[classes[&(file, scope)][0]]));
        // What the class has from others is reported with its own.
        let lang = classes.values().next().and_then(|m| langs[m[0]]);
        for c in tree.extended_by(at, within, lang) {
            again |= c.again;
            let from = classes.get_key_value(&(c.file, c.scope)).map(|(k, _)| *k);
            of.extend(from.filter(|k| !of.contains(k)));
        }
        let members = of
            .iter()
            .flat_map(|c| classes[c].iter().map(move |&t| (*c, t)));
        let ran = |&(class, t): &(Place<'_>, usize)| {
            let name = tests[t].name.as_str();
            !skipped.contains(&(place, name, false))
                && (plain.contains(&(class, name)) || !skipped.contains(&(place, name, true)))
        };
        let members: Vec<(Place<'_>, usize)> = members.filter(ran).collect();
        let first = (at.to_string(), within.to_vec());
        let first = obs.hints.first_cases.get(&first).copied().unwrap_or(0) as usize;
        let here = if failed {
            Observation::Failed
        } else if known && first >= members.len() && (members.len() == 1 || !again) {
            Observation::Passed
        } else {
            Observation::Ambiguous
        };
        for (_, t) in members {
            cases.entry(t).or_default().push(place);
            let said = said.entry(t).or_insert(here);
            if here == Observation::Failed || *said == Observation::Ambiguous {
                *said = here;
            }
        }
    }
    said.retain(|&t, said| {
        let new = by_test[t] == Observation::NotObserved;
        if new {
            by_test[t] = *said;
        }
        new && *said == Observation::Ambiguous
    });
    (said.into_keys().collect(), cases)
}

/// The file and the class of a result.
type Place<'a> = (&'a str, &'a [String]);

/// The cases that Gradle reports without their test: which can be of one, by
/// their place, and what there is at each.
struct Unnamed<'a> {
    of: BTreeMap<usize, Vec<Place<'a>>>,
    at: HashMap<Place<'a>, Vec<usize>>,
}

/// The number of a case that is reported without its test: `[1] 5, 10`,
/// `repetition 1 of 3`.
pub(crate) fn case_number(name: &str) -> Option<u32> {
    if let Some(of) = name.strip_prefix("repetition ") {
        let (n, all) = of.split_once(" of ")?;
        return n.parse().ok().filter(|_| all.parse::<u32>().is_ok());
    }
    name.strip_prefix('[')?.split_once(']')?.0.parse().ok()
}

/// The names a test may have for a result called `name`: all of it, or what
/// is left when its suite, module or class comes first and its parameters
/// last. Nearly all are parts of the name, and stay that.
struct Keys {
    whole: String,
    parts: BTreeSet<(usize, usize)>,
    /// `charge doubles` for Rails' `test_charge_doubles`.
    title: Option<String>,
}

impl Keys {
    fn iter(&self) -> impl Iterator<Item = &str> {
        let parts = self.parts.iter().map(|&(from, to)| &self.whole[from..to]);
        parts.chain(self.title.as_deref())
    }
}

/// Those of the given lengths.
fn keys(name: &str, lengths: &HashSet<usize>) -> Keys {
    let whole = squeeze(name);
    let mut parts = BTreeSet::new();
    // What stands there, without the white space around it.
    let mut add = |from: usize, to: usize| {
        let s = &whole[from..to];
        let from = to - s.trim_start().len();
        let to = from + whole[from..to].trim_end().len();
        if from < to && lengths.contains(&(to - from)) {
            parts.insert((from, to));
        }
    };
    let mut forms = vec![whole.len()];
    forms.extend(whole.strip_suffix("()").map(str::len));
    // `test_x[a b]`, `param(int)[1]`, `Adds(x: 1)`, `adds()`.
    forms.extend(['[', '('].iter().filter_map(|&cut| whole.find(cut)));
    for end in forms.into_iter().filter(|&end| end > 0) {
        add(0, end);
        // Where the part before a `:` or `/` begins.
        let mut last = 0;
        for (i, c) in whole[..end].char_indices() {
            if matches!(c, ' ' | ':' | '.' | '/' | '#') {
                add(i + 1, end);
            }
            // `tests::adds::case_1` (rstest), `TestAdd/zero` (Go).
            if matches!(c, ':' | '/') {
                add(last, i);
                add(0, i);
                last = i + 1;
            }
        }
    }
    // Minitest's `it` blocks: `test_0001_adds two numbers`.
    if let Some(rest) = whole.strip_prefix("test_")
        && let Some((n, title)) = rest.split_once('_')
        && n.len() == 4
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        add(whole.len() - title.len(), whole.len());
    }
    // Rails: `test "charge doubles"` is the method `test_charge_doubles`.
    let title = whole.strip_prefix("test_");
    let title = title.map(|t| t.replace('_', " ").trim().to_string());
    Keys {
        title: title.filter(|t| !t.is_empty()),
        whole,
        parts,
    }
}

/// White space as one space, as XML attributes and reporters write it. A title
/// can have a code for a terminal in it, which an output has lost.
fn squeeze(s: &str) -> String {
    let s = crate::plain::plain(s);
    flat(&s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A line break or a tab in a title as a space. TAP writes it as `\n`, and
/// nothing tells that from a title with a backslash in it.
fn flat(s: &str) -> std::borrow::Cow<'_, str> {
    const WRITTEN: [&str; 6] = ["\\n", "\\t", "\\r", "\\b", "\\f", "\\v"];
    match s.contains('\\') && WRITTEN.iter().any(|w| s.contains(w)) {
        true => WRITTEN
            .iter()
            .fold(s.to_string(), |s, w| s.replace(w, " "))
            .into(),
        false => s.into(),
    }
}

/// Whether `name` can be what `t` is called when it runs: a part of its title
/// is put together then.
pub(crate) fn may_be_called(t: &TestCase, name: &str) -> bool {
    placeholders(&squeeze(&t.name)).is_some()
        && title_pattern(t).is_none_or(|p| fits_pattern(&squeeze(name), &p))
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
#[derive(Default, Clone)]
struct Fit {
    tests: BTreeSet<usize>,
    /// What speaks against it.
    weak: Option<&'static str>,
    /// It ran in a class that has the test from the one it is declared in.
    heir: bool,
    /// Only the name speaks for it.
    guess: bool,
    /// Something of the project that is not in the list made it.
    explained: bool,
}

impl Fit {
    /// The result is of one of these, or of one of `other`.
    fn or(mut self, other: Self) -> Self {
        self.tests.extend(other.tests);
        self.weak = Some(SEVERAL_CLASSES);
        self
    }
}

/// The candidates that `r` fits best, and what speaks against that fit.
fn best(
    r: &Seen<'_>,
    candidates: &BTreeSet<usize>,
    tests: &[TestCase],
    langs: &[Option<Language>],
    tree: &Tree<'_>,
) -> Fit {
    let js = std::cell::OnceCell::new();
    let mut top = 0;
    let mut out = BTreeSet::new();
    // Those that only a class of another name can have run.
    let mut elsewhere: BTreeSet<usize> = BTreeSet::new();
    for &i in candidates {
        let s = match langs[i] {
            Some(Language::JavaScript | Language::TypeScript | Language::Tsx) => {
                let r = js.get_or_init(|| JsResult::new(r));
                fit_js(r, &tests[i], &tree.scripts[i], tree)
            }
            Some(Language::Rust) => match fit_rust(r, &tests[i], &tree.crates[i], tree) {
                0 => 0,
                // What else is there is not read so deep.
                _ if tests[i].scope.len() > crates::DEEPEST => UNDECLARED,
                fit => fit,
            },
            lang => fit(r, &tests[i], lang, tree),
        };
        if s > 0 && s % 100 == INHERITED && has_classes(langs[i]) {
            elsewhere.insert(i);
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
        let mut weak = weak(top, out.iter().any(|&i| langs[i] == Some(Language::Rust)));
        // A suite of a name that the source does not have, and several tests
        // that it can have reported.
        if top % 100 == UNKNOWN_GROUP
            && out.iter().all(|&i| langs[i] == Some(Language::Ruby))
            && candidates.len() > 1
        {
            weak = Some(OTHER_CLASS);
        }
        if weak.is_none() && tree.is_of_several_files(r, &out, tests, langs) {
            weak = Some(SEVERAL_FILES);
        }
        if weak.is_none() && out.iter().all(|&i| langs[i] == Some(Language::Go)) {
            weak = tree.other_package(r, &out, tests);
        }
        return Fit {
            tests: out,
            weak,
            ..Fit::default()
        };
    }
    // What the source says of the class was not found: without a project
    // nothing speaks against it.
    Fit {
        tests: elsewhere,
        weak: tree.root.map(|_| OTHER_CLASS),
        ..Fit::default()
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

/// Ruby: the result is in a class or group that the source does not name.
const UNKNOWN_GROUP: u32 = 5;

/// The name fits, and the suites that the result is in are not the test's.
const WEAK: u32 = 2;

/// The name fits, and a test of another file may have the same one.
const WEAK_TITLE: u32 = 3;

/// No `mod` leads to the Rust file, and its directory fits.
const UNDECLARED: u32 = 4;

/// Two Rust files can have the test.
const SEVERAL_CRATES: u32 = 6;

/// What speaks against a fit of this score.
fn weak(score: u32, rust: bool) -> Option<&'static str> {
    match score % 100 {
        UNDECLARED if rust => Some(NOT_DECLARED),
        SEVERAL_CRATES if rust => Some(OTHER_CRATE),
        WEAK => Some(OTHER_SUITE),
        WEAK_TITLE => Some(OTHER_FILE),
        _ => None,
    }
}

/// A method that a class in another place may have inherited.
const INHERITED: u32 = 1;

/// The project's files, read when a result asks for them.
struct Project<'a> {
    root: Option<&'a Path>,
    /// Those that have a test in the list.
    own: BTreeSet<&'a str>,
    texts: places::Texts<'a>,
    /// Titles that tests of JavaScript files can have.
    titles: std::cell::OnceCell<titles::Titles>,
    lists: Option<titles::Lists<'a>>,
    tests: &'a [TestCase],
}

impl<'a> Project<'a> {
    fn new(root: Option<&'a Path>, tests: &'a [TestCase]) -> Self {
        Self {
            root,
            own: tests.iter().map(|t| t.file.as_str()).collect(),
            texts: places::Texts::new(root),
            titles: std::cell::OnceCell::new(),
            lists: root.map(titles::Lists::new),
            tests,
        }
    }

    /// Whether something around a test that is called like a file is a suite: it
    /// is a title of the source, or not that of a file of tests.
    fn is_suite(&self, name: &str) -> bool {
        let path = Path::new(name);
        let is = |t: &TestCase| t.name == name || t.scope.iter().any(|s| s == name);
        let is_own = |f: &&str| path.ends_with(f) || Path::new(f).ends_with(path);
        self.tests.iter().any(is) || !Language::is_test_file(path) && !self.own.iter().any(is_own)
    }

    /// What speaks against a pass in suites of which some, `depths` titles from
    /// the outermost, were skipped with all in them.
    fn in_a_skipped(&self, r: &Seen<'_>, depths: &[usize]) -> Option<&'static str> {
        // TAP has the suites as what a result is within.
        let by_suites = r.within.is_empty() || r.within == ["test"];
        let around = if by_suites { r.suites } else { r.within };
        let around: Vec<String> = around.iter().map(|s| squeeze(s)).collect();
        let hides = |n: &usize| self.titles()?.hides(&around[..*n], &squeeze(r.name));
        let is = depths.iter().any(|n| hides(n).unwrap_or(true));
        is.then_some(SUITE_SKIPPED)
    }

    fn titles(&self) -> Option<&titles::Titles> {
        let (root, lists) = (self.root?, self.lists.as_ref()?);
        let new = || {
            let is = |&i: &usize| is_script(Language::from_path(Path::new(&self.tests[i].file)));
            let listed: Vec<usize> = (0..self.tests.len()).filter(is).collect();
            titles::Titles::new(root, self.tests, &listed, lists)
        };
        Some(self.titles.get_or_init(new))
    }
}

/// By the name of a Go test, with the last part of its package or without:
/// the directory and the path of each file that declares it.
type OtherPackages = HashMap<(String, Option<String>), Vec<(Vec<String>, String)>>;

/// What the project's files say about where results are from.
struct Tree<'a> {
    project: Project<'a>,
    outside: std::rc::Rc<outside::Outside>,
    sources: files::Files<'a>,
    /// Go modules, and the directory of each.
    modules: Vec<(String, String)>,
    go: go_build::GoRun,
    cargo: places::Cargo,
    classes: classes::Classes,
    /// What else can have made a result of a test, by its file and line; and
    /// whether that result names its file.
    elsewhere_too: std::cell::RefCell<HashMap<(String, usize), (titles::Elsewhere, bool)>>,
    /// The names of the results with their suites, where one report has all
    /// of them.
    whole_names: HashSet<String>,
    /// The results that others are in, by their paths.
    around: HashSet<String>,
    /// How often the test files of a Go directory declare each function.
    functions: std::cell::RefCell<HashMap<String, HashMap<String, usize>>>,
    /// The test files that declare a Go test of each name.
    packages: std::cell::OnceCell<OtherPackages>,
    /// What the results are compared with, for each test in the list.
    scripts: Vec<Script>,
    crates: Vec<places::Crate>,
    /// Every result says exactly which suites it is in, and some are in one.
    exact_suites: bool,
    /// TAP that does not say which of its results are those of suites.
    untyped: bool,
    /// A JUnit report is among the results.
    in_report: bool,
    nests: bool,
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
        (obs, outside): (&'a ObservedTests, std::rc::Rc<outside::Outside>),
        seen: &[Seen<'_>],
        tests: &'a [TestCase],
        langs: &[Option<Language>],
    ) -> Self {
        let root = project.root;
        let named = seen
            .iter()
            .map(|r| (r.file, r.within))
            .chain(seen.iter().map(|r| ("", r.suites)));
        let sources = files::Files::new(
            root,
            command,
            (&obs.hints, outside.clone()),
            project.own.clone(),
            named,
        );
        let go = langs.contains(&Some(Language::Go));
        let rust =
            langs.contains(&Some(Language::Rust)) && can_print(&obs.formats, Some(Language::Rust));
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
                    .or_insert_with(|| match root {
                        Some(_) => cargo.places(&t.file),
                        None => usual_places(&t.file),
                    })
                    .clone(),
                _ => places::Crate::default(),
            })
            .collect();
        Self {
            project,
            outside,
            sources,
            modules: if go {
                crate::observed::go_modules(root)
            } else {
                Vec::new()
            },
            go: go_build::GoRun::new(command),
            cargo,
            classes: Default::default(),
            elsewhere_too: Default::default(),
            whole_names: whole_names(obs, seen, langs),
            around: match obs.hints.without_suites {
                true => HashSet::new(),
                false => paths_around(seen),
            },
            functions: Default::default(),
            packages: Default::default(),
            scripts,
            crates,
            exact_suites: obs.formats == ["tap"],
            untyped: obs.formats == ["tap"] && !obs.hints.without_suites,
            in_report: obs.formats.iter().any(|f| f == "junit-xml"),
            nests: seen
                .iter()
                .any(|r| r.within.iter().chain(r.suites).any(|w| !is_js_file(w))),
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

    /// Why a Go result that does not say its package by its whole path is not
    /// known to be of `members`: a package without a test in the list has a
    /// test of its name.
    fn other_package(
        &self,
        r: &Seen<'_>,
        members: &BTreeSet<usize>,
        tests: &[TestCase],
    ) -> Option<&'static str> {
        static FUNC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?m)^func\s+((?:Test|Fuzz|Example|Benchmark)\w*)\s*\(")
                .expect("a valid pattern")
        });
        let said = r.within.first().map(String::as_str);
        let root = self.root.filter(|_| r.file.is_empty())?;
        if said.is_some_and(|p| p.contains('/')) {
            return None;
        }
        let dir_of = |file: &str| -> Vec<String> {
            let mut p: Vec<String> = parts(file).iter().map(|s| s.to_string()).collect();
            p.pop();
            p
        };
        let known = self.packages.get_or_init(|| {
            let mut out: OtherPackages = HashMap::new();
            for file in self.sources.all() {
                let dir = dir_of(file);
                // Go does not look for packages there.
                let hidden =
                    |d: &String| d == "vendor" || d == "testdata" || d.starts_with(['_', '.']);
                if !file.ends_with("_test.go") || dir.iter().any(hidden) {
                    continue;
                }
                let at: Vec<&str> = dir.iter().map(String::as_str).collect();
                let package = self.package_of(&at).unwrap_or_default();
                let last = package.rsplit('/').next().unwrap_or_default();
                for c in FUNC.captures_iter(&self.texts.get(file).whole) {
                    for part in [Some(last.to_string()), None] {
                        let of = out.entry((c[1].to_string(), part)).or_default();
                        of.push((dir.clone(), file.clone()));
                    }
                }
            }
            out
        });
        let name = r.name.trim();
        let name = name.split('/').next().unwrap_or(name).to_string();
        let files = known.get(&(name, said.map(str::to_string)))?;
        let own: BTreeSet<Vec<String>> = members.iter().map(|&i| dir_of(&tests[i].file)).collect();
        let is_other = |(dir, file): &(Vec<String>, String)| {
            !own.contains(dir) && self.go.builds(root, file).0 != Some(false)
        };
        // Go's module of that name alone is a whole path.
        let whole = said.is_some_and(|p| {
            let is = |d: &Vec<String>| {
                let at: Vec<&str> = d.iter().map(String::as_str).collect();
                self.package_of(&at).as_deref() == Some(p)
            };
            own.iter().any(is)
        });
        (!whole && files.iter().any(is_other)).then_some(SEVERAL_PACKAGES)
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

    /// The tests that made a result, going by every call of the project that
    /// makes one: its title, the suites around it and its file. `None` when
    /// no call explains the result.
    fn made_by(&self, r: &JsResult<'_>) -> Option<Fit> {
        let titles = self.root.and(self.titles())?;
        let files = self.files_of(r);
        // One that the report has under its whole name did not make a result
        // that has another.
        let is_known = |i: usize| {
            let name = titles.whole_name(i);
            name.is_some_and(|n| self.whole_names.contains(&n))
        };
        let (readings, inner) = r.readings(self);
        let mut makers = BTreeMap::new();
        for reading in readings {
            let free = reading.free;
            let is_there = |i: usize, m: &titles::Made| {
                files.as_ref().is_none_or(|f| titles.is_run_in(m, f)) && !(free && is_known(i))
            };
            makers.extend(titles.makers(&[reading], &is_there));
        }
        // A reporter that gives only the innermost suite.
        for &i in inner.iter().flat_map(|s| titles.in_suite(s, &r.name)) {
            let is_there = |f| titles.is_run_in(&titles.made[i], f);
            if files.as_ref().is_none_or(is_there) && !is_known(i) {
                makers.entry(i).or_default();
            }
        }
        let here = |m: &titles::Made| files.as_ref().is_none_or(|f| f.contains(&*m.file));
        let test = |i: &usize| titles.made[*i].test.filter(|_| here(&titles.made[*i]));
        let tests: BTreeSet<usize> = makers.keys().filter_map(test).collect();
        if makers.is_empty() {
            return None;
        }
        let mut known = self.elsewhere_too.borrow_mut();
        // What is in the way is a call that is not in the list: one whose
        // title is written before one that may only turn out the same.
        let others = makers.iter().filter(|(i, _)| test(i).is_none());
        let other = others.min_by_key(|(i, _)| titles.made[**i].title().is_none());
        for &t in &tests {
            if let Some((&i, data)) = other {
                let made = &titles.made[i];
                let found = titles::Elsewhere {
                    file: made.file.clone(),
                    line: made.line,
                    data: data.clone(),
                };
                let key = (self.tests[t].file.clone(), self.tests[t].line);
                known.entry(key).or_insert((found, files.is_some()));
            }
        }
        Some(Fit {
            weak: (tests.len() < makers.len()).then_some(OTHER_FILE),
            tests,
            ..Fit::default()
        })
    }

    /// Whether a call that is not in the list can have made a result that
    /// the calls of the project do not explain, and that fits `found`.
    fn other_maker(&self, r: &JsResult<'_>, found: &BTreeSet<usize>) -> Option<&'static str> {
        let titles = self.root.and(self.titles())?;
        // Exact suites that are not around it speak against it.
        if self.exact_suites || r.nested {
            return None;
        }
        let files = self.files_of(r);
        let mut others = titles.others(&r.name);
        let made = others.find(|m| {
            files.as_ref().is_none_or(|f| titles.is_run_in(m, f))
                && (!r.suites || r.said.split(BETWEEN).any(|s| titles.is_in(m, s)))
        })?;
        for &t in found {
            let found = titles::Elsewhere {
                file: made.file.clone(),
                line: made.line,
                data: None,
            };
            let key = (self.tests[t].file.clone(), self.tests[t].line);
            let mut known = self.elsewhere_too.borrow_mut();
            known.entry(key).or_insert((found, files.is_some()));
        }
        Some(OTHER_FILE)
    }

    /// The files that a result can be of, when it names one.
    fn files_of(&self, r: &JsResult<'_>) -> Option<HashSet<&str>> {
        let meant = || self.meant(r.file, true);
        let names = |of: paths::Meant| of.iter().map(|&f| self.files()[f].as_str()).collect();
        (!r.file.is_empty()).then(|| names(meant()))
    }

    /// What keeps `t` from being credited, for people.
    fn reason(&self, why: &'static str, t: &TestCase) -> String {
        let known = self.elsewhere_too.borrow();
        let key = (t.file.clone(), t.line);
        let Some((other, named)) = known.get(&key).filter(|_| why == OTHER_FILE) else {
            return why.to_string();
        };
        let titles::Elsewhere { file, line, data } = other;
        let data = data.as_ref();
        let data = data.map_or(String::new(), |d| format!(", which reads titles from {d},"));
        if **file == *t.file {
            return format!(
                "the call in line {line} of {file}{data} can have the same title in the same suites, and its result does not tell which of the two it is of. Give the test a title or a suite of its own"
            );
        }
        if *named {
            return format!(
                "a function in {file}{data} can make a test of the same title for the file that its result names. Give the test a title of its own"
            );
        }
        let instead = match self.in_report {
            // Node before 24, or a reporter that has to be told.
            true => {
                "or have the report name the file of each test, as node's `junit` reporter does from Node 24 on"
            }
            false => {
                "or use an output that names the file of each test, as node's `junit` reporter does from Node 24 on"
            }
        };
        format!(
            "its result names no file, and a test of {file}{data} can have its title. Give the test a title of its own, {instead}"
        )
    }

    /// What speaks against a result for these tests when the runner starts
    /// outside of the project.
    fn doubt(
        &self,
        whose: &Option<outside::Whose>,
        r: &Seen<'_>,
        fit: &[usize],
        tests: &[TestCase],
        langs: &[Option<Language>],
    ) -> Option<&'static str> {
        match whose {
            Some(outside::Whose::Unclear(_)) => Some(OUTSIDE_FILE),
            Some(outside::Whose::Nameless) if !has_place(r, langs) => {
                let is_sure = |&t: &usize| {
                    outside::has_whole_classes(langs[t])
                        && !r.within.is_empty()
                        && !self.outside.is_beside(&tests[t].file)
                };
                (!fit.iter().all(is_sure)).then_some(OUTSIDE_NAME)
            }
            _ => None,
        }
    }

    /// All source files of the project.
    fn files(&self) -> &[String] {
        self.sources.all()
    }

    fn file(&self, file: &str) -> Option<usize> {
        self.sources.number(file)
    }

    fn meant(&self, path: &str, report: bool) -> paths::Meant {
        self.sources.meant(path, report)
    }

    fn modules_meant(&self, name: &[&str]) -> Vec<usize> {
        self.sources.modules_meant(name)
    }

    /// Whether a path in a report can be that of `file`.
    fn is_meant(&self, path: &str, file: &str) -> bool {
        self.file(file)
            .is_some_and(|f| self.meant(path, true).contains(&f))
    }

    /// Whether the path in `r` can be of a file that has something of the
    /// name of the test found, and is not that test's. For languages whose
    /// other tests are not known by their classes or titles.
    fn is_of_several_files(
        &self,
        r: &Seen<'_>,
        found: &BTreeSet<usize>,
        tests: &[TestCase],
        langs: &[Option<Language>],
    ) -> bool {
        let mut found = found.iter();
        let (Some(&t), None) = (found.next(), found.next()) else {
            return false;
        };
        let by_path = has_classes(langs[t]) && !r.file.is_empty();
        if !by_path || self.root.is_none() {
            return false;
        }
        let of = self.meant(r.file, true);
        of.len() > 1
            && of.iter().map(|&f| &self.files()[f]).any(|f| {
                *f != tests[t].file && self.texts.get(f).whole.contains(tests[t].name.as_str())
            })
    }

    /// Whether the class of these names, or one that it extends, runs once
    /// for each of its arguments.
    fn runs_again(&self, file: &str, scope: &[String], lang: Option<Language>) -> bool {
        let of = self.root.zip(lang).zip(self.file(file));
        let Some(((root, lang), file)) = of else {
            return false;
        };
        let Some(family) = self.classes.of(lang, root, self.files()) else {
            return false;
        };
        // So does what is in it.
        (1..=scope.len()).any(|n| {
            let at = family.at(file, &scope[..n]);
            at.iter().any(|&c| family.runs_again(c))
        })
    }

    /// What results can say of where a Go file is: its directory, its package
    /// and the last part of that, or for the root of a module the `.` of
    /// gotestsum. `None` when it is in no module.
    fn go_places(&self, file: &str) -> Option<BTreeSet<String>> {
        let mut dir = parts(file);
        dir.pop();
        let package = self.package_of(&dir)?;
        let last = package.rsplit('/').next().unwrap_or(&package).to_string();
        let mut all: BTreeSet<_> = [format!("./{}", dir.join("/")), last].into();
        if self.is_module(&package) {
            all.insert(".".to_string());
        }
        all.insert(package);
        Some(all)
    }

    fn is_module(&self, package: &str) -> bool {
        self.modules.iter().any(|(name, _)| name == package)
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
}

/// The Go tests of one name.
#[derive(Default)]
struct InPackages {
    all: Vec<usize>,
    /// By what [`Tree::go_places`] says; and those in no module.
    at: HashMap<String, Vec<usize>>,
    nowhere: Vec<usize>,
}

impl InPackages {
    fn add(&mut self, t: usize, places: &Option<BTreeSet<String>>) {
        self.all.push(t);
        match places {
            Some(places) => {
                for p in places {
                    self.at.entry(p.clone()).or_default().push(t);
                }
            }
            None => self.nowhere.push(t),
        }
    }

    /// Those that a result can be of: all to which [`go_place`] gives more
    /// than nothing.
    fn of<'a>(
        &'a self,
        r: &Seen<'_>,
        tree: &Tree<'_>,
    ) -> impl Iterator<Item = &'a usize> + use<'a> {
        let place = match r.within.first() {
            _ if !r.file.is_empty() => Some(format!("./{}", parts(r.file).join("/"))),
            Some(p)
                if !p.contains('/') || crate::observed::package_dir(&tree.modules, p).is_some() =>
            {
                Some(p.clone())
            }
            _ => None,
        };
        let (at, others) = match &place {
            Some(p) => (self.at.get(p).map_or(&[][..], Vec::as_slice), &self.nowhere),
            None => (&self.all[..], &self.nowhere),
        };
        let others = if place.is_some() { &others[..] } else { &[] };
        at.iter().chain(others)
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

/// The name of a result as pytest writes it, without its parameters.
fn pytest_name<'a>(r: &Seen<'a>) -> Option<&'a str> {
    let id = r.name.trim();
    let bare = match id.find('[') {
        Some(i) if id.ends_with(']') => &id[..i],
        _ => id,
    };
    bare.contains("::").then_some(bare)
}

fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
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
fn fit(r: &Seen<'_>, t: &TestCase, lang: Option<Language>, tree: &Tree<'_>) -> u32 {
    match lang {
        Some(Language::Python) => fit_python(r, t, tree),
        Some(Language::Go) => fit_go(r, t, tree),
        Some(Language::Java | Language::Kotlin | Language::CSharp) => fit_class(r, t, tree),
        Some(Language::Ruby) => fit_ruby(r, t, tree),
        _ => u32::from(squeeze(r.name) == squeeze(&t.name)),
    }
}

/// The score of a result that names the test's file: that weighs more than
/// names.
fn with_file(rest: u32) -> u32 {
    if rest == 0 { 0 } else { 100 + rest }
}

fn fit_python(r: &Seen<'_>, t: &TestCase, tree: &Tree<'_>) -> u32 {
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
        return match tree.is_meant(r.file, &t.file) {
            // Also under its own name, where another file imports it.
            false if !scope.is_empty() && by_class > 0 => INHERITED,
            false => 0,
            true => with_file(by_class),
        };
    }
    if r.within.is_empty() {
        return if names.is_empty() { 10 } else { class(&names) };
    }
    // JUnit XML: `tests.test_m.TestA`, the file and the class in one.
    let said = class_parts(r.within);
    if said.first() == Some(&"__main__") && said[1..] == scope {
        return 5;
    }
    let file = tree.file(&t.file);
    let is = said.ends_with(&scope) && said.len() > scope.len() && {
        let module = &said[..said.len() - scope.len()];
        file.is_some_and(|f| tree.modules_meant(module).contains(&f))
    };
    match is {
        true => with_file(20),
        false if !scope.is_empty() => INHERITED,
        false => 0,
    }
}

/// Where Cargo looks for `file` by itself: without a project there is no more
/// to go by.
fn usual_places(file: &str) -> places::Crate {
    let of = rust_paths(file).into_iter();
    places::Crate {
        package: None,
        roots: of
            .map(|(krate, root, modules)| places::RootFile {
                krate,
                root,
                modules,
                names: None,
                package: None,
            })
            .collect(),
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

/// The paths that a test can have in its crate, as results write them.
fn rust_names(t: &TestCase, places: &places::Crate) -> BTreeSet<String> {
    let usual = usual_places(&t.file).roots;
    let name = t.name.trim_start_matches("r#");
    let own = t.scope.iter().map(String::as_str).chain([name]);
    let of = places.roots.iter().chain(&usual);
    of.map(|of| {
        let modules = of.modules.iter().map(String::as_str);
        modules.chain(own.clone()).collect::<Vec<_>>().join("::")
    })
    .collect()
}

/// The paths of the Rust tests that a result can be of: all that
/// [`fit_rust`] takes for one.
fn paths_said(r: &Seen<'_>) -> BTreeSet<String> {
    let part = |s: &str| s.trim().trim_start_matches("r#").to_string();
    let said: Vec<String> = r.name.split("::").map(part).collect();
    let mut whole: Vec<String> = r
        .within
        .iter()
        .flat_map(|w| w.split("::"))
        .map(str::to_string)
        .collect();
    whole.extend(said.iter().cloned());
    let mut out = BTreeSet::new();
    for path in [&said[..], &whole[..], &whole[1..]] {
        out.insert(path.join("::"));
        out.insert(path[..path.len().saturating_sub(1)].join("::"));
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
    let place = |of: &places::RootFile, tail: &[&str]| -> u32 {
        let places::RootFile {
            krate: own,
            root,
            modules,
            names,
            package,
        } = of;
        // The directory of the build says it, from Cargo 1.100 on.
        if let ([_, said], Some(own), false) = (r.within, package, r.file.is_empty())
            && said != own
        {
            return 0;
        }
        let mut full: Vec<&str> = modules.iter().map(String::as_str).collect();
        full.extend(tail);
        if !is(&full) {
            return 0;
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
            return 0;
        };
        // Two packages may each have the test; their names tell.
        match of_crate(own, root, names.as_ref()) {
            Some(same) => place + if same { 5 } else { 0 },
            None => 0,
        }
    };
    let mut top = 0;
    let mut path: Vec<&str> = Vec::new();
    for of in &places.roots {
        let fits = place(of, &tail);
        if fits > top {
            top = fits;
            path = of.modules.iter().map(String::as_str).collect();
        }
    }
    if top > 0 {
        // Another file can have a test of this path, in the list or not.
        path.extend(&tail);
        let others = tree.cargo.others(&path, &t.file);
        let name = &tail[tail.len() - 1..];
        let is_other = others.iter().any(|o| place(o, name) >= top);
        return if is_other { SEVERAL_CRATES } else { top };
    }
    if tree.root.is_none() || !places.roots.is_empty() {
        return 0;
    }
    // No declaration that is read here leads to the file: a macro can have
    // made one. Where its directory says it is, a crate may have another.
    let taken = |of: &places::RootFile| {
        let modules: Vec<&str> = of.modules.iter().map(String::as_str).collect();
        let inline = t.scope.iter().map(String::as_str);
        let whole: Vec<&str> = modules.iter().copied().chain(inline).collect();
        [modules, whole]
            .iter()
            .any(|m| !m.is_empty() && tree.cargo.has_module(places.package, m))
    };
    let guess = usual_places(&t.file).roots.into_iter().map(|of| {
        let names = tree.cargo.crates(places.package, &of.root);
        places::RootFile { names, ..of }
    });
    let mut guess = guess.filter(|of| place(of, &tail) > 0);
    if guess.any(|of| !taken(&of)) {
        UNDECLARED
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
            let is_root = || package == "." && tree.is_module(&own);
            return if own.rsplit('/').next() == Some(package) || is_root() {
                50
            } else {
                0
            };
        }
        // Go writes the whole path, and a report can leave out the module.
        // Any other is of another module.
        if !own.ends_with(&format!("/{package}")) {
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

fn fit_class(r: &Seen<'_>, t: &TestCase, tree: &Tree<'_>) -> u32 {
    let whole = squeeze(r.name);
    let rows = t.kind == TestKind::Parameterised && t.file.ends_with(".cs");
    let bare = bare_name(&whole, rows);
    let titled = is_titled(&whole, t.titles.iter().map(|s| squeeze(s)));
    let own = squeeze(&t.name);
    // Gradle: `charge (sandbox)()`.
    let called = whole.strip_suffix("()") == Some(&own);
    if !titled && !called && bare != own && whole != own {
        return 0;
    }
    let within = plain_classes(r.within, &t.file);
    let class = class_fit(&class_parts(&within), &t.scope, &t.file);
    if r.file.is_empty() {
        return class;
    }
    match tree.is_meant(r.file, &t.file) {
        false if class == INHERITED => INHERITED,
        false => 0,
        true => with_file(class),
    }
}

/// `text` from each of its words on.
fn ends(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices(' ').map(|(i, _)| &text[i + 1..])
}

/// The name of a method for a test of Minitest or Rails.
fn is_called_ruby(said: &str, own: &str) -> bool {
    let close = |s: &str| s.split_whitespace().collect::<String>();
    let numbered = said
        .strip_prefix("test_")
        .and_then(|s| s.get(4..))
        .and_then(|s| s.strip_prefix('_'));
    let rails = said.strip_prefix("test_");
    close(said) == close(own)
        || numbered.is_some_and(|s| close(s) == close(own))
        || rails.is_some_and(|s| s == squeeze(own).replace(' ', "_"))
}

/// A result's name without the parameters of its case. `parameterised`: C#
/// tests with rows, where MSTest puts a space before the data.
fn bare_name(whole: &str, parameterised: bool) -> &str {
    let bare = match whole.find('(') {
        // `adds()`, `param(int)[1]`, `Adds(x: 1)`: no space before it.
        Some(i) if !whole[..i].ends_with(' ') => &whole[..i],
        Some(i) if parameterised => whole[..i].trim_end(),
        _ => whole,
    };
    match bare.find('[') {
        Some(i) if whole.ends_with(']') => &bare[..i],
        _ => bare,
    }
}

/// Whether one of these titles is the result's.
fn is_titled(whole: &str, mut titles: impl Iterator<Item = String>) -> bool {
    titles.any(|s| s == whole || (!s.is_empty() && whole.strip_suffix("()") == Some(&s)))
}

fn fit_ruby(r: &Seen<'_>, t: &TestCase, tree: &Tree<'_>) -> u32 {
    let close = |s: &str| s.split_whitespace().collect::<String>();
    let own = close(&t.name);
    let name = close(r.name);
    let mut full: String = t.scope.iter().map(|s| close(s)).collect();
    full.push_str(&own);
    let mut by_name = if is_called_ruby(r.name, &t.name) {
        let class = class_parts(r.within);
        match class.last() {
            None => 10,
            Some(c) if t.scope.iter().any(|s| s == c) => 20,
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
                with_file(20)
            } else {
                0
            };
        }
    }
    if r.file.is_empty() {
        return by_name;
    }
    if !tree.is_meant(r.file, &t.file) {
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
    with_file(by_name)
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
    /// Its class is its title, as jest-junit has it for a test in no suite.
    is_class: bool,
    /// Node 22 wrote it, which lists each suite in the one around it.
    nested: bool,
    /// Vitest wrote it, which puts ` > ` between the suites and the title.
    joined: bool,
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
            is_class: r.within.iter().any(|w| squeeze(w) == name),
            nested: r.within == ["test"],
            joined: suites.iter().any(|s| s == "vitest tests"),
            name,
        }
    }
}

impl JsResult<'_> {
    /// How the result can be read, and the suite that it is in when that may
    /// be the innermost of several.
    fn readings(&self, tree: &Tree<'_>) -> (Vec<titles::Reading>, Option<&str>) {
        let name = self.name.as_str();
        let exact = tree.exact_suites || self.nested;
        let mut out = Vec::new();
        let mut inner = None;
        let mut add = |around: &str| {
            let around: Vec<&str> = around.split(BETWEEN).filter(|s| !s.is_empty()).collect();
            let mut cuts = Vec::new();
            let mut at = 0;
            for suite in &around {
                if !exact {
                    cuts.extend(suite.match_indices(' ').map(|(i, _)| at + i + 1));
                }
                at += suite.len() + 1;
                cuts.push(at);
            }
            let text = [&around[..], &[name]].concat().join(" ");
            out.push(titles::Reading {
                text,
                cuts,
                title: Some(at),
                free: false,
            });
        };
        if self.suites {
            // A class that is the same for all says nothing about this one.
            // Where all suites are given, one can be called like the test.
            if exact || self.class.is_empty() || tree.one_class {
                add(&self.said);
                if !exact && !self.said.contains(BETWEEN) && !self.said.is_empty() {
                    inner = Some(self.said.as_str());
                }
            } else {
                // jest-junit puts the title behind the suites.
                let class = self.class.strip_suffix(name).filter(|_| !exact);
                let class = class.filter(|c| c.ends_with([' ', '\u{1f}']));
                if class.is_none() && !exact && !self.class.contains([' ', '\u{1f}']) {
                    inner = Some(self.class.as_str());
                }
                add(class.map_or(self.class.as_str(), str::trim_end));
            }
            if self.is_class && !exact {
                add("");
            }
        } else if exact && tree.nests {
            add("");
        } else {
            out.push(titles::Reading {
                text: name.to_string(),
                cuts: Vec::new(),
                title: None,
                free: true,
            });
        }
        // Its name can have the suites too.
        let last = self.said.rsplit(BETWEEN).next().unwrap_or_default();
        let has_suites = match self.suites {
            true if last.is_empty() => self.joined,
            true => name.len() > last.len() && name.contains(last),
            false => true,
        };
        if has_suites && !(exact && tree.nests) {
            for sep in [" ", " > ", " \u{203a} ", " - ", ": ", " / "] {
                if !name.contains(sep) || self.joined && sep != " > " {
                    continue;
                }
                let mut text = String::new();
                let mut cuts = Vec::new();
                for part in name.split(sep) {
                    if !text.is_empty() {
                        text.push(' ');
                        cuts.push(text.len());
                    }
                    text += part;
                }
                out.push(titles::Reading {
                    text,
                    cuts,
                    title: None,
                    free: false,
                });
            }
        }
        (out, inner)
    }
}

/// The names of the results of one report, with the suites that each is in.
fn whole_names(
    obs: &ObservedTests,
    seen: &[Seen<'_>],
    langs: &[Option<Language>],
) -> HashSet<String> {
    let mut out = HashSet::new();
    if obs.formats.len() > 1 || !langs.iter().any(|l| is_script(*l)) {
        return out;
    }
    for r in seen {
        let r = JsResult::new(r);
        for around in [&r.said, &r.class] {
            if !around.is_empty() {
                out.insert(format!("{} {}", around.replace(BETWEEN, " "), r.name));
                // jest-junit puts the title behind the suites.
                out.insert(around.replace(BETWEEN, " "));
            }
        }
        for sep in [" > ", " \u{203a} ", " - ", ": ", " / "] {
            if r.name.contains(sep) {
                out.insert(r.name.replace(sep, " "));
            }
        }
        out.insert(r.name);
    }
    out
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

fn fit_js(r: &JsResult<'_>, t: &TestCase, own: &Script, tree: &Tree<'_>) -> u32 {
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
        // The rest of the name can be that of another test in another suite.
        match r.suites && suite_fit(r, own, name, tree) == WEAK {
            true => WEAK,
            false => 8,
        }
    } else {
        0
    };
    if by_name == 0 {
        return 0;
    }
    if r.file.is_empty() {
        return by_name;
    }
    if tree.is_meant(r.file, &t.file) {
        with_file(by_name)
    } else {
        0
    }
}

/// How well the suites that a result is listed under are those around a
/// test: [`WEAK`] when they are others.
fn suite_fit(r: &JsResult<'_>, own: &Script, title: &str, tree: &Tree<'_>) -> u32 {
    if !r.class.is_empty() && !tree.exact_suites {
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
    // jest-junit puts the title behind the suites.
    let end = rest.strip_suffix(title).filter(|_| !exact && !nested);
    other.push_str(end.unwrap_or(rest));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reader_takes_a_text_that_ends_anywhere() {
        use letters::*;
        let all = [
            ("a.py", PYTHON),
            ("b.py", BASE),
            ("a.test.mjs", JS),
            ("names.mjs", NAMES),
            ("lib.rs", RUST),
            ("pay.rs", RUST_TEST),
            ("pay_test.go", GO),
            ("PayTest.java", JAVA),
            ("Store.java", STORE),
            ("PayTest.kt", KOTLIN),
            ("Store.kt", KSTORE),
            ("PayTests.cs", CSHARP),
            ("Store.cs", CSTORE),
            ("pay_test.rb", RUBY),
            ("store.rb", MIX),
        ];
        std::thread::scope(|s| {
            let each = ["\u{e9}", "\u{20ac}", "\u{1f600}"].map(|letter| {
                s.spawn(move || {
                    let dir = tempfile::tempdir().unwrap();
                    let mut cuts = 0;
                    for (name, text) in all {
                        let text = text.replace('~', letter);
                        for at in 0..=text.len() {
                            let (a, b) = text.as_bytes().split_at(at);
                            read_all(dir.path(), name, a);
                            read_all(dir.path(), name, b);
                            cuts += 1;
                        }
                    }
                    (letter, cuts)
                })
            });
            // A reader that panics ends its thread before the last cut.
            for thread in each {
                let (letter, cuts) = thread.join().expect("a reader panicked");
                let ends = |(_, text): &(&str, &str)| text.replace('~', letter).len() + 1;
                assert_eq!(cuts, all.iter().map(ends).sum::<usize>());
            }
        });
    }

    /// What reads a file of this name, each once.
    fn read_all(dir: &Path, name: &str, bytes: &[u8]) {
        std::fs::write(dir.join(name), bytes).unwrap();
        let text = &String::from_utf8_lossy(bytes);
        let lang = Language::from_path(Path::new(name)).unwrap();
        places::read_each(text, is_script(Some(lang)));
        skips::read(text, "");
        match lang {
            Language::Rust => crates::read_each(text),
            Language::Go => drop(go_build::GoRun::new(Some("go test")).builds(dir, name)),
            l if is_script(Some(l)) => titles::read_each(text),
            l => {
                classes::Classes::default().of(l, dir, &[name.to_string()]);
            }
        }
    }
}
