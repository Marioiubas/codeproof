//! Per-test execution evidence parsed from test-runner output.
//!
//! A passing suite exit code only proves that *something* passed. A mapped test
//! that was never compiled (for example a Rust file missing its `mod` line) or
//! never collected must not count as evidence. This module recognises runner
//! output formats that name each executed test and records which tests were
//! observed passing, failing or ignored.
//!
//! Only formats that list every executed test are parsed. When the output uses
//! a format that does not name individual tests (pytest without `-v`, Jest or
//! Vitest default reporters), no per-test evidence is produced and the verifier
//! reports that limitation instead of guessing.

use crate::model::ObservedTests;
use std::collections::BTreeSet;

/// Parses per-test outcomes from combined runner output.
///
/// Returns `None` when no recognised per-test line is present.
pub fn parse_observed_tests(stdout: &str, stderr: &str, complete: bool) -> Option<ObservedTests> {
    let mut passed = BTreeSet::new();
    let mut failed = BTreeSet::new();
    let mut ignored = BTreeSet::new();
    let mut formats = BTreeSet::new();
    let tap = stdout.contains("TAP version") || stderr.contains("TAP version");

    for line in stdout.lines().chain(stderr.lines()) {
        let line = line.trim_end();
        if let Some((name, outcome)) = parse_libtest(line) {
            formats.insert("libtest");
            record(name, outcome, &mut passed, &mut failed, &mut ignored);
        } else if let Some((name, outcome)) = parse_go_test(line) {
            formats.insert("go-test");
            record(name, outcome, &mut passed, &mut failed, &mut ignored);
        } else if let Some((name, outcome)) = parse_pytest(line) {
            formats.insert("pytest");
            record(name, outcome, &mut passed, &mut failed, &mut ignored);
        } else if tap && let Some((name, outcome)) = parse_tap(line) {
            formats.insert("tap");
            record(name, outcome, &mut passed, &mut failed, &mut ignored);
        }
    }

    if formats.is_empty() {
        return None;
    }
    Some(ObservedTests {
        formats: formats.into_iter().map(str::to_string).collect(),
        complete,
        passed: passed.into_iter().collect(),
        failed: failed.into_iter().collect(),
        ignored: ignored.into_iter().collect(),
        located: Vec::new(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

fn record(
    name: &str,
    outcome: Outcome,
    passed: &mut BTreeSet<String>,
    failed: &mut BTreeSet<String>,
    ignored: &mut BTreeSet<String>,
) {
    let name = name.trim().to_string();
    if name.is_empty() {
        return;
    }
    match outcome {
        Outcome::Passed => passed.insert(name),
        Outcome::Failed => failed.insert(name),
        Outcome::Ignored => ignored.insert(name),
    };
}

/// `test path::to::name ... ok` (also `FAILED`, `ignored`, `ignored, reason`).
fn parse_libtest(line: &str) -> Option<(&str, Outcome)> {
    let rest = line.strip_prefix("test ")?;
    let (name, result) = rest.rsplit_once(" ... ")?;
    let outcome = if result == "ok" {
        Outcome::Passed
    } else if result == "FAILED" {
        Outcome::Failed
    } else if result.starts_with("ignored") {
        Outcome::Ignored
    } else {
        return None;
    };
    Some((name, outcome))
}

/// `--- PASS: TestName (0.00s)` from `go test -v` (subtests are indented).
fn parse_go_test(line: &str) -> Option<(&str, Outcome)> {
    let rest = line.trim_start().strip_prefix("--- ")?;
    let (word, rest) = rest.split_once(": ")?;
    let outcome = match word {
        "PASS" => Outcome::Passed,
        "FAIL" => Outcome::Failed,
        "SKIP" => Outcome::Ignored,
        _ => return None,
    };
    let name = rest.rsplit_once(" (").map_or(rest, |(n, _)| n);
    Some((name, outcome))
}

/// `tests/test_x.py::TestA::test_b PASSED [ 50%]` (verbose) or
/// `PASSED tests/test_x.py::test_b` (`-rA` summary).
fn parse_pytest(line: &str) -> Option<(&str, Outcome)> {
    fn outcome_of(word: &str) -> Option<Outcome> {
        match word {
            "PASSED" | "XPASS" => Some(Outcome::Passed),
            "FAILED" | "ERROR" => Some(Outcome::Failed),
            "SKIPPED" | "XFAIL" => Some(Outcome::Ignored),
            _ => None,
        }
    }
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let second = words.next()?;
    if first.contains("::")
        && let Some(o) = outcome_of(second)
    {
        return Some((first, o));
    }
    if second.contains("::")
        && let Some(o) = outcome_of(first)
    {
        return Some((second, o));
    }
    None
}

/// `ok 3 - name` / `not ok 3 - name # SKIP` (TAP, only when a TAP header was seen).
fn parse_tap(line: &str) -> Option<(&str, Outcome)> {
    let t = line.trim_start();
    let (failed, rest) = if let Some(r) = t.strip_prefix("not ok ") {
        (true, r)
    } else {
        (false, t.strip_prefix("ok ")?)
    };
    let (num, name) = rest.split_once(' ')?;
    if !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let name = name.trim_start_matches("- ");
    let (name, directive) = match name.split_once(" # ") {
        Some((n, d)) => (n, Some(d.to_ascii_uppercase())),
        None => (name, None),
    };
    let skipped = directive
        .as_deref()
        .is_some_and(|d| d.starts_with("SKIP") || d.starts_with("TODO"));
    let outcome = if skipped {
        Outcome::Ignored
    } else if failed {
        Outcome::Failed
    } else {
        Outcome::Passed
    };
    Some((name, outcome))
}

/// Reduces a runner-reported test id to the bare test name CodeProof extracts
/// from source: the last `::`/`.` segment, without pytest parameter suffixes.
pub fn leaf_name(full: &str) -> &str {
    let no_params = match full.find('[') {
        Some(i) if full.ends_with(']') => &full[..i],
        _ => full,
    };
    no_params.rsplit("::").next().unwrap_or(no_params).trim()
}

/// Outcome of looking a source test up in the observed set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Passed,
    Failed,
    Ignored,
    NotObserved,
}

/// True when a results file's path names the repository file `file`:
/// `./spec/a_spec.rb` and `/ci/work/spec/a_spec.rb` both name `spec/a_spec.rb`.
fn same_file(reported: &str, file: &str) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_start_matches("./").to_string();
    let (r, f) = (norm(reported), norm(file));
    let ends = |long: &str, short: &str| long == short || long.ends_with(&format!("/{short}"));
    !r.is_empty() && !f.is_empty() && (ends(&r, &f) || ends(&f, &r))
}

impl ObservedTests {
    /// Looks up a test by the name CodeProof extracted from source.
    ///
    /// Matching is by leaf name (or full name for TAP-style titles), so two
    /// tests sharing a name in different modules are indistinguishable here.
    /// Prefer [`ObservedTests::observe_at`] when the test's file is known.
    pub fn observe(&self, test_name: &str) -> Observation {
        self.lookup(test_name, None)
    }

    /// As [`ObservedTests::observe`], but a result that names its file
    /// counts only for a test in that file.
    pub fn observe_at(&self, test_name: &str, file: &str) -> Observation {
        self.lookup(test_name, Some(file))
    }

    /// Looks up a test, by the names its runner reports it under when those
    /// are not its own.
    pub fn observe_test(&self, test: &crate::model::TestCase) -> Observation {
        if test.reported_as.is_empty() {
            return self.observe_at(&test.name, &test.file);
        }
        let ran = |set: &[String], outcome: &str| {
            test.reported_as.iter().any(|name| {
                set.contains(name)
                    || self.located.iter().any(|r| {
                        r.outcome == outcome && r.name == *name && same_file(&r.file, &test.file)
                    })
            })
        };
        if ran(&self.failed, "failed") {
            Observation::Failed
        } else if ran(&self.ignored, "ignored") {
            Observation::Ignored
        } else if ran(&self.passed, "passed") {
            Observation::Passed
        } else {
            Observation::NotObserved
        }
    }

    fn lookup(&self, test_name: &str, file: Option<&str>) -> Observation {
        let named = |full: &str| full == test_name || leaf_name(full) == test_name;
        let hit = |set: &[String], outcome: &str| {
            set.iter().any(|full| named(full))
                || self.located.iter().any(|r| {
                    r.outcome == outcome
                        && named(&r.name)
                        && file.is_none_or(|f| same_file(&r.file, f))
                })
        };
        if hit(&self.failed, "failed") {
            Observation::Failed
        } else if hit(&self.passed, "passed") {
            Observation::Passed
        } else if hit(&self.ignored, "ignored") {
            Observation::Ignored
        } else {
            Observation::NotObserved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_libtest_lines() {
        let out = "running 3 tests\ntest tests::adds ... ok\ntest it_fails ... FAILED\ntest slow ... ignored, takes long\n";
        let obs = parse_observed_tests(out, "", true).expect("libtest");
        assert_eq!(obs.formats, vec!["libtest"]);
        assert_eq!(obs.observe("adds"), Observation::Passed);
        assert_eq!(obs.observe("it_fails"), Observation::Failed);
        assert_eq!(obs.observe("slow"), Observation::Ignored);
        assert_eq!(obs.observe("orphan"), Observation::NotObserved);
    }

    #[test]
    fn parses_pytest_verbose_and_summary() {
        let out = "tests/test_a.py::TestX::test_one PASSED [ 50%]\nFAILED tests/test_a.py::test_two[1-2] - assert\n";
        let obs = parse_observed_tests(out, "", true).expect("pytest");
        assert_eq!(obs.observe("test_one"), Observation::Passed);
        assert_eq!(obs.observe("test_two"), Observation::Failed);
    }

    #[test]
    fn parses_go_test_verbose() {
        let out = "=== RUN   TestAdd\n--- PASS: TestAdd (0.00s)\n    --- FAIL: TestDiv/zero (0.01s)\n--- SKIP: TestSlow (0.00s)\n";
        let obs = parse_observed_tests(out, "", true).expect("go");
        assert_eq!(obs.observe("TestAdd"), Observation::Passed);
        assert_eq!(obs.observe("TestDiv/zero"), Observation::Failed);
        assert_eq!(obs.observe("TestSlow"), Observation::Ignored);
    }

    #[test]
    fn tap_requires_header() {
        assert!(parse_observed_tests("ok 1 - adds numbers\n", "", true).is_none());
        let obs = parse_observed_tests(
            "TAP version 13\nok 1 - adds numbers\nnot ok 2 - rejects # SKIP later\n",
            "",
            true,
        )
        .expect("tap");
        assert_eq!(obs.observe("adds numbers"), Observation::Passed);
        assert_eq!(obs.observe("rejects"), Observation::Ignored);
    }

    #[test]
    fn unrecognised_output_yields_none() {
        assert!(parse_observed_tests("....\n4 passed in 0.1s\n", "", true).is_none());
        assert!(parse_observed_tests(" ✓ src/a.test.ts (3 tests) 4ms\n", "", true).is_none());
    }

    #[test]
    fn non_ascii_names_do_not_panic() {
        let obs = parse_observed_tests("test café::naïve ... ok\n", "", true).expect("libtest");
        assert_eq!(obs.observe("naïve"), Observation::Passed);
    }
}
