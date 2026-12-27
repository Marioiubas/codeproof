//! What to do when a run does not name each test, and which tests such a run
//! can have run beside one that does.

use super::outside::Outside;
use super::skips::{self, CanSkip, Skipped};
use super::{can_print, language, match_results_about};
use crate::analyzer::subtests::Focus;
use crate::config::RequirementSpec;
use crate::language::Language;
use crate::model::{ObservedTests, ResultHints, RunSkips, TestCase};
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
    /// One starts outside of the project: see [`super::outside`].
    outside: bool,
}

impl Runners {
    pub(crate) fn read(root: &Path, command: Option<&str>) -> Self {
        let outside = Outside::of_command(Some(root), command);
        let (of, all) = outside.runners();
        Self {
            root: root.to_path_buf(),
            of,
            all,
            outside: outside.is_nameless(),
        }
    }

    pub(crate) fn is_outside(&self) -> bool {
        self.outside
    }

    fn has(&self, by: By) -> bool {
        self.of.contains(&by)
    }
}

/// The languages that a runner is for. Of [`By::Named`] and others nothing is
/// known.
fn languages(by: By) -> &'static [Language] {
    use Language::*;
    match by {
        By::Pytest | By::Unittest => &[Python],
        By::Cargo | By::Nextest => &[Rust],
        By::Go => &[Go],
        By::Ruby | By::Rspec => &[Ruby],
        By::Surefire | By::Gradle => &[Java, Kotlin],
        By::Dotnet => &[CSharp],
        By::Tap | By::Jest | By::Vitest | By::Mocha => &[JavaScript, TypeScript, Tsx],
        By::Bun | By::Deno | By::Playwright => &[JavaScript, TypeScript, Tsx],
        _ => &[],
    }
}

/// Whether `test`, which `obs` does not name, can have run all the same in a
/// runner beside, whose output does not name each test. `skips` and `can` are
/// what was read of that.
///
/// Something has to show that a runner of its language ran beside: what it
/// printed, or the command. Else nothing ran it.
pub(crate) fn is_unlisted(
    obs: &ObservedTests,
    (skips, can): (&RunSkips, &CanSkip),
    runners: &Runners,
    test: &TestCase,
) -> bool {
    let Some(lang) = language(test) else {
        return false;
    };
    let mut in_file = obs.formats.iter();
    let in_file = in_file.any(|f| crate::results_import::is_file_format(f));
    // unittest and Minitest run only what is in a class.
    let ran = !test.scope.is_empty() && skips.ran.contains(&lang);
    if in_file {
        // Unless it is that of another one, the file is of that very run.
        return ran && runners.has(By::Pytest) && runners.has(By::Unittest);
    }
    if ran {
        return true;
    }
    // Cargo and Go have a sum behind the names, too.
    let is_covered = can_print(&obs.formats, Some(lang));
    if is_covered && matches!(lang, Language::Rust | Language::Go | Language::Python) {
        return false;
    }
    // One that lists its tests says which of them ran.
    let is_script = super::is_script(Some(lang));
    let of_it = |r: &&crate::model::ReportedSkips| r.of.contains(&lang);
    if is_script && skips.listed.is_some() || skips.reported.iter().filter(of_it).any(|r| r.lists) {
        return can.is_listed(test);
    }
    let printed = skips.reported.iter().any(|r| of_it(&r));
    let started = !is_covered && runners.of.iter().any(|by| languages(*by).contains(&lang));
    printed || started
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
                Some(By::Mocha) => Way::File("mocha --reporter mocha-junit-reporter"),
                Some(By::Playwright) => Way::File("playwright test --reporter=junit"),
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
