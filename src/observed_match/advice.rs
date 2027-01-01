//! What to do when a run does not name each test, and which tests such a run
//! can have run beside one that does.

use super::outside::{Outside, languages};
use super::skips::{self, CanSkip, Skipped};
use super::{Matches, language, match_results_about};
use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::model::{ObservedTests, ResultHints, RunSkips, TestCase};
use crate::observed::Observation;
use crate::run_outcome::By;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The runners that a command starts.
#[derive(Default)]
pub(crate) struct Runners {
    root: PathBuf,
    of: Vec<By>,
    /// There are no others.
    all: bool,
    /// Where they start.
    outside: Outside,
}

impl Runners {
    pub(crate) fn read(root: &Path, command: Option<&str>, tests: &[TestCase]) -> Self {
        let mut outside = Outside::of_command(Some(root), command);
        outside.look_at(tests.iter().map(|t| t.file.as_str()));
        let (of, all) = outside.runners();
        Self {
            root: root.to_path_buf(),
            of,
            all,
            outside,
        }
    }

    pub(crate) fn is_outside(&self) -> bool {
        self.outside.is_nameless()
    }

    /// See [`Matches::may_be_beside`]: of a test that `unittest -v` or
    /// `minitest -v` names.
    pub(crate) fn may_be_beside(&self, test: &TestCase) -> bool {
        language(test).is_some_and(|lang| self.outside.may_be_beside(test, lang))
    }

    /// See [`Outside::may_be_elsewhere`].
    pub(crate) fn may_be_elsewhere(&self, test: &TestCase) -> bool {
        language(test).is_some_and(|l| self.outside.may_be_elsewhere(&test.file, &test.name, l))
    }

    /// See [`Outside::copy_of`].
    pub(crate) fn copy_of(&self, test: &TestCase) -> Option<String> {
        self.outside.copy_of(&test.file)
    }

    fn has(&self, by: By) -> bool {
        self.of.contains(&by)
    }
}

/// Whether `test`, which `obs` does not name, can have run all the same in a
/// runner beside, whose output does not name each test. `skips` is what was read
/// of that, and `listed` are the matches of [`listed_beside`].
///
/// Only what is printed shows that: the sum of a run of its language that
/// ended, with a test that passed. What the command or a script mentions may
/// not have run. A sum does not say where its run was, so there is none if one
/// for this language starts in another member.
pub(crate) fn is_unlisted(
    obs: &ObservedTests,
    (skips, listed): (&RunSkips, &[Matches]),
    runners: &Runners,
    test: &TestCase,
    spec: &RequirementSpec,
) -> bool {
    let Some(lang) = language(test) else {
        return false;
    };
    if runners.outside.is_outside(lang) {
        return false;
    }
    // Nothing in the command can have run it: the sum is that of an old log.
    let can = |by: &By| matches!(languages(*by), of if of.is_empty() || of.contains(&lang));
    if runners.all && !runners.of.iter().any(can) {
        return false;
    }
    let mut in_file = obs.formats.iter();
    let in_file = in_file.any(|f| crate::results_import::is_file_format(f));
    // unittest and Minitest run only what is in a class.
    let of_unittest = lang == Language::Python && skips.finished.by_unittest;
    // With `-v` it lists them.
    let in_class = !test.scope.is_empty() && (!skips.verbose || is_named(skips, test));
    if in_file {
        // Unless it is that of another one, the file is of that very run.
        let both = runners.has(By::Pytest) && runners.has(By::Unittest);
        return of_unittest && in_class && both;
    }
    if of_unittest && in_class {
        return true;
    }
    // Lines that name each test have a sum behind them, too.
    let has = |f: &str| obs.formats.iter().any(|of| of == f);
    let is_script = super::is_script(Some(lang));
    let is_covered = match lang {
        Language::Python => has("pytest"),
        Language::Rust => has("libtest"),
        Language::Go => has("go-test"),
        _ => is_script && has("tap"),
    };
    // One that lists its tests says which of them ran.
    let names =
        |o: &ObservedTests| !o.passed.is_empty() || o.located.iter().any(|r| r.outcome == "passed");
    let lists = |r: &crate::model::ReportedSkips| r.of.contains(&lang) && r.lists;
    if is_script && skips.listed.as_ref().is_some_and(names) || skips.reported.iter().any(lists) {
        let passed = |m: &Matches| m.for_requirement(test, spec).0 == Observation::Passed;
        return listed.iter().any(passed);
    }
    !is_covered && skips.finished.of.contains(&lang)
}

/// The tests that runs beside list as passed in lines that are no evidence of
/// it, as those of node's `spec` reporter.
pub(crate) fn listed_beside(
    root: &Path,
    command: Option<&str>,
    skips: &RunSkips,
    tests: &[TestCase],
    focuses: &[Focus],
) -> Vec<Matches> {
    let reported = skips.reported.iter().filter(|r| r.lists);
    let all = reported.filter_map(|r| r.results.as_ref());
    all.chain(&skips.listed)
        .map(|obs| match_results_about(Some(root), command, obs, tests, focuses))
        .collect()
}

/// What the output of such a runner says of the skips of `test`. Its counts
/// can be of another one in the same output: they say only that it can be.
pub(crate) fn skipped_beside(
    (skips, can): (&RunSkips, &CanSkip),
    tests: &[TestCase],
    focuses: &[Focus],
    test: &TestCase,
    spec: &RequirementSpec,
) -> Option<Skipped> {
    let of_unittest = language(test) != Some(Language::Python) || skips.by_unittest;
    match skips::of(skips, can, tests, focuses, test, spec)? {
        Skipped::Counted(n) | Skipped::Perhaps(n) => of_unittest.then_some(Skipped::Perhaps(n)),
        said => Some(said),
    }
}

/// The tests that some run names as failed in an output that is no evidence of
/// a pass, by file, line and name.
pub(crate) fn named_as_failed(
    root: &Path,
    command: Option<&str>,
    skips: &RunSkips,
    tests: &[TestCase],
    focuses: &[Focus],
) -> BTreeSet<(String, usize, String)> {
    let failed = skips.failed.iter();
    let failed = failed.map(|(class, name)| skips::result(class.clone(), name, "failed"));
    let failed = ObservedTests {
        formats: Vec::new(),
        complete: true,
        passed: Vec::new(),
        failed: Vec::new(),
        ignored: Vec::new(),
        located: failed.collect(),
        hints: ResultHints::default(),
    };
    let reported = skips.reported.iter().filter_map(|r| r.results.as_ref());
    let all = reported.chain(&skips.listed).chain([&failed]);
    let mut out = BTreeSet::new();
    for obs in all {
        let placed = obs.located.iter().any(|r| r.outcome == "failed");
        if obs.failed.is_empty() && !placed {
            continue;
        }
        let matches = match_results_about(Some(root), command, obs, tests, focuses);
        let is_failed = |t: &&TestCase| {
            matches.of(t) == crate::observed::Observation::Failed && !matches.is_flaky(t)
        };
        let failed = tests.iter().filter(is_failed);
        out.extend(failed.map(|t| (t.file.clone(), t.line, t.name.clone())));
    }
    out
}

/// Whether the output of unittest or Minitest names `test`, whatever it says
/// of it.
fn is_named(run: &RunSkips, test: &TestCase) -> bool {
    let mut named = run.passed.iter().chain(&run.shown).chain(&run.failed);
    named.any(|(_, name)| *name == test.name) || run.named.iter().any(|n| n.name == test.name)
}

/// The mapped tests that the list of unittest or Minitest leaves out: by their
/// names, with what that means.
pub(crate) fn not_named(
    tests: &[&TestCase],
    run: Option<&RunSkips>,
    runners: &Runners,
) -> Option<String> {
    let run = run.filter(|r| r.verbose && r.reported.is_empty())?;
    let is_left_out = |t: &&&TestCase| {
        let mine = language(t).is_some_and(|l| run.ran.contains(&l));
        mine && !t.scope.is_empty() && !is_named(run, t) && !runners.has(By::Pytest) && runners.all
    };
    let names: Vec<&str> = tests
        .iter()
        .filter(is_left_out)
        .map(|t| t.name.as_str())
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "The runner lists the tests that it ran, and does not name these mapped test(s): {}. A filter (`-k`, `-n`) or the way in which tests are looked for can leave them out: run them, too.",
            names.join(", ")
        )
    })
}

/// The runner of a test in JavaScript: the one that its file takes its
/// functions from, or else the one that the command starts.
fn of_script(runners: &Runners, test: &TestCase) -> Option<By> {
    const FROM: &[(&str, By)] = &[
        ("vitest", By::Vitest),
        ("@jest/globals", By::Jest),
        ("node:test", By::Tap),
        ("bun:test", By::Bun),
        ("@playwright/test", By::Playwright),
        ("mocha", By::Mocha),
    ];
    let text = std::fs::read_to_string(runners.root.join(&test.file)).unwrap_or_default();
    let has = |name: &str| {
        ['"', '\'']
            .iter()
            .any(|q| text.contains(&format!("{q}{name}{q}")))
    };
    let by_file = FROM.iter().find(|(name, _)| has(name)).map(|(_, by)| *by);
    let is_script = |by: &&By| {
        matches!(
            by,
            By::Vitest | By::Jest | By::Tap | By::Bun | By::Playwright | By::Mocha | By::Deno
        )
    };
    by_file.or_else(|| {
        let mut of = runners.of.iter().filter(is_script);
        let first = of.next()?;
        of.all(|by| by == first).then_some(*first)
    })
}

/// What names a test in a run.
enum Way {
    /// Lines that are evidence.
    Lines(&'static str),
    /// Its lines are read for skips and failures alone: a results file, and
    /// how it writes one.
    File(&'static str),
    Unknown,
}

/// What names each of these tests in a run, for people. `run` is what was
/// read of the last one.
pub(crate) fn names_each(tests: &[&TestCase], run: Option<&RunSkips>, runners: &Runners) -> String {
    let by_bun = run.is_some_and(|r| r.by_bun);
    let listed = |t: &TestCase| run.filter(|r| r.verbose).map(|r| is_named(r, t));
    let of = |t: &&TestCase| match language(t) {
        None => Way::Unknown,
        Some(Language::Rust) => Way::Lines("cargo test without -q"),
        Some(Language::Python) => match listed(t) {
            Some(true) => Way::Lines(
                "pytest -v, or python -m unittest -v -b, where --buffer keeps what a test prints apart from its result",
            ),
            // unittest runs only what is in a class.
            Some(false) if runners.has(By::Pytest) || t.scope.is_empty() => Way::Lines("pytest -v"),
            Some(false) if runners.all => Way::Unknown,
            _ => Way::Lines("pytest -v, python -m unittest -v -b"),
        },
        Some(Language::Ruby) if runners.has(By::Rspec) || t.file.ends_with("_spec.rb") => {
            Way::File("rspec --format json --out rspec.json")
        }
        Some(Language::Ruby) if listed(t).is_some() => Way::Unknown,
        Some(Language::Ruby) => Way::Lines("ruby test_x.rb -v for Minitest"),
        Some(Language::Go) => Way::Lines("go test -v"),
        Some(Language::TypeScript | Language::Tsx | Language::JavaScript) => {
            match of_script(runners, t).filter(|_| !by_bun) {
                _ if by_bun => Way::File(BUN),
                Some(By::Bun) => Way::File(BUN),
                Some(By::Vitest) => Way::File(
                    "vitest run --reporter=default --reporter=junit --outputFile.junit=junit.xml",
                ),
                Some(By::Jest) => Way::File("jest --reporters=default --reporters=jest-junit"),
                Some(By::Mocha) => {
                    Way::File("mocha --reporter xunit --reporter-option output=junit.xml")
                }
                Some(By::Playwright) => Way::File(
                    "PLAYWRIGHT_JUNIT_OUTPUT_NAME=junit.xml playwright test --reporter=list,junit",
                ),
                Some(By::Deno) => Way::File("deno test --junit-path=junit.xml"),
                _ => Way::Lines("node --test --test-reporter=tap"),
            }
        }
        // Their consoles are read for skips and failures alone.
        Some(Language::Java | Language::Kotlin | Language::CSharp) => Way::Unknown,
    };
    const BUN: &str = "bun test --reporter=junit --reporter-outfile=junit.xml";
    let (mut lines, mut files) = (BTreeSet::new(), BTreeSet::new());
    for t in tests {
        match of(t) {
            Way::Lines(way) => lines.insert(way),
            Way::File(way) => files.insert(way),
            Way::Unknown => false,
        };
    }
    let join = |ways: BTreeSet<&str>| ways.into_iter().collect::<Vec<_>>().join(", ");
    let kinds = match files.iter().any(|f| f.starts_with("rspec")) {
        true => "JUnit XML, TRX, RSpec's JSON",
        false => "JUnit XML, TRX",
    };
    let mut results = format!("a results file of the runner in `[project] results` ({kinds})");
    if !files.is_empty() {
        results.push_str(&format!(", as of {}", join(files)));
    }
    match lines.is_empty() {
        true => results,
        false => format!("a verbose reporter ({}) or {results}", join(lines)),
    }
}
