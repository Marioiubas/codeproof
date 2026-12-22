//! Per-test results read from the files a test runner writes: JUnit XML
//! (Gradle, Maven Surefire, pytest `--junitxml`, Jest/Vitest reporters,
//! `dotnet test --logger junit`), CTRF JSON, Visual Studio TRX and RSpec
//! JSON. Any runner that can write one of these yields `observed`
//! evidence, whatever its console output looks like.
//!
//! Only files written by this run count: a file last modified before the
//! test command started is a leftover from an earlier run and is refused,
//! so a stale green report can never stand in for this run's results.
//!
//! ```toml
//! [project]
//! test_command = "gradle test"
//! results = ["build/test-results/test/*.xml"]
//! ```

use crate::model::{LocatedResult, ObservedTests};
use crate::results_xml::{self, Event, attr};
use globset::{Glob, GlobSetBuilder};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::SystemTime;

/// Largest results file read.
const MAX_RESULTS_BYTES: u64 = 64 * 1024 * 1024;
/// Most files read for one run.
const MAX_RESULTS_FILES: usize = 10_000;

/// What reading the configured results files found.
#[derive(Debug, Default)]
pub struct Imported {
    pub observed: Option<ObservedTests>,
    /// Files that matched but predate the run, or could not be read or
    /// parsed, each with the reason.
    pub refused: Vec<String>,
}

/// Reads the results files under `root` matching `patterns` that were
/// written at or after `since`.
pub fn import(root: &Path, patterns: &[String], since: SystemTime) -> Imported {
    // The run is over when its results are read: a later timestamp cannot
    // have been written by it.
    let until = SystemTime::now();
    let mut out = Imported::default();
    if patterns.is_empty() {
        return out;
    }
    let mut builder = GlobSetBuilder::new();
    for p in patterns {
        match Glob::new(p.trim_start_matches("./")) {
            Ok(g) => {
                builder.add(g);
            }
            Err(e) => out.refused.push(format!("{p}: invalid pattern ({e})")),
        }
    }
    let Ok(set) = builder.build() else {
        return out;
    };
    // Results directories are usually ignored by git: walk them anyway.
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .git_exclude(false)
        .git_global(false)
        .ignore(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules")))
        .build();
    let (mut passed, mut failed, mut ignored) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut located = BTreeSet::new();
    let mut formats = BTreeSet::new();
    let mut complete = true;
    let mut read = 0usize;
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if !set.is_match(&rel_s) {
            continue;
        }
        if read >= MAX_RESULTS_FILES {
            out.refused.push(format!(
                "more than {MAX_RESULTS_FILES} results files; the rest were not read"
            ));
            complete = false;
            break;
        }
        let Ok(meta) = entry.metadata() else {
            out.refused.push(format!("{rel_s}: unreadable"));
            continue;
        };
        if meta.len() > MAX_RESULTS_BYTES {
            out.refused
                .push(format!("{rel_s}: larger than {MAX_RESULTS_BYTES} bytes"));
            complete = false;
            continue;
        }
        match meta.modified() {
            Ok(m) if is_fresh(m, since) && !is_future(m, until) => {}
            Ok(m) if is_future(m, until) => {
                out.refused.push(format!(
                    "{rel_s}: modified after this run ended (clock skew or a restored file)"
                ));
                continue;
            }
            Ok(_) => {
                out.refused
                    .push(format!("{rel_s}: written before this test run (stale)"));
                continue;
            }
            Err(_) => {
                out.refused
                    .push(format!("{rel_s}: modification time unavailable"));
                continue;
            }
        }
        // The walk never follows links; the read does not either (at any
        // component), takes only a regular file, and is capped: in isolated
        // mode the container wrote this tree (`crate::confined`).
        let text = match crate::confined::read_confined(root, entry.path(), MAX_RESULTS_BYTES)
            .map(String::from_utf8)
        {
            Ok(Ok(text)) => text,
            Ok(Err(_)) => {
                out.refused.push(format!("{rel_s}: not UTF-8 text"));
                continue;
            }
            Err(e) => {
                out.refused.push(format!("{rel_s}: unreadable ({e:#})"));
                continue;
            }
        };
        read += 1;
        match parse(&text) {
            Some(parsed) => {
                formats.insert(parsed.format);
                if let Some(why) = &parsed.contradiction {
                    out.refused
                        .push(format!("{rel_s}: only its failures were read: {why}"));
                    complete = false;
                } else if let Some((listed, total)) = parsed.short {
                    out.refused.push(format!(
                        "{rel_s}: it lists {listed} of the {total} tests it counts"
                    ));
                    complete = false;
                }
                for (name, outcome, file) in parsed.results {
                    if parsed.contradiction.is_some() && outcome != Outcome::Failed {
                        continue;
                    }
                    if let Some(file) = file.filter(|f| !f.trim().is_empty()) {
                        located.insert(LocatedResult {
                            name,
                            file,
                            outcome: match outcome {
                                Outcome::Passed => "passed",
                                Outcome::Failed => "failed",
                                Outcome::Ignored => "ignored",
                            }
                            .to_string(),
                        });
                        continue;
                    }
                    match outcome {
                        Outcome::Passed => passed.insert(name),
                        Outcome::Failed => failed.insert(name),
                        Outcome::Ignored => ignored.insert(name),
                    };
                }
            }
            None => {
                out.refused
                    .push(format!("{rel_s}: not a recognised results format"));
                complete = false;
            }
        }
    }
    if !formats.is_empty() {
        out.observed = Some(ObservedTests {
            formats: formats.into_iter().map(str::to_string).collect(),
            complete,
            passed: passed.into_iter().collect(),
            failed: failed.into_iter().collect(),
            ignored: ignored.into_iter().collect(),
            located: located.into_iter().collect(),
        });
    }
    out
}

/// True for the formats this module reads (as opposed to runner output).
pub fn is_file_format(format: &str) -> bool {
    matches!(format, "junit-xml" | "ctrf" | "trx" | "rspec-json")
}

/// Modified more than a second after `until`.
fn is_future(modified: SystemTime, until: SystemTime) -> bool {
    modified
        .duration_since(until)
        .is_ok_and(|d| d > std::time::Duration::from_secs(1))
}

/// Written at or after `since`, to the second: file systems with coarse
/// timestamps round down, so the start is compared at the same precision.
fn is_fresh(modified: SystemTime, since: SystemTime) -> bool {
    let secs = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    secs(modified) >= secs(since)
}

/// Combines runner-output observations with imported ones.
pub fn merge(a: Option<ObservedTests>, b: Option<ObservedTests>) -> Option<ObservedTests> {
    match (a, b) {
        (None, x) | (x, None) => x,
        (Some(a), Some(b)) => {
            let join = |x: Vec<String>, y: Vec<String>| -> Vec<String> {
                x.into_iter()
                    .chain(y)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            };
            Some(ObservedTests {
                formats: join(a.formats, b.formats),
                // Either source alone lists every test it saw.
                complete: a.complete || b.complete,
                passed: join(a.passed, b.passed),
                failed: join(a.failed, b.failed),
                ignored: join(a.ignored, b.ignored),
                located: a
                    .located
                    .into_iter()
                    .chain(b.located)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// Name, outcome and, when the format reports it, the test's source file.
type Results = Vec<(String, Outcome, Option<String>)>;

/// What one results file says.
struct Parsed {
    format: &'static str,
    results: Results,
    /// Why the file's passes are not believed: it is damaged, or it says
    /// elsewhere that something failed. Only its failures then count.
    contradiction: Option<String>,
    /// How many tests it lists and how many it counts, when it counts more.
    short: Option<(u64, u64)>,
}

impl Parsed {
    /// `failed` and `total` are the file's own counts; `listed_failed` is
    /// how many failures its list holds.
    fn new(
        format: &'static str,
        results: Results,
        listed: u64,
        listed_failed: u64,
        failed: u64,
        total: u64,
    ) -> Self {
        Parsed {
            format,
            results,
            contradiction: (failed > listed_failed)
                .then(|| format!("it counts {failed} failure(s) and lists {listed_failed}")),
            short: (total > listed).then_some((listed, total)),
        }
    }
}

/// Recognises the format by content and reads it.
fn parse(text: &str) -> Option<Parsed> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(t).ok()?;
        if let Some(tests) = v.pointer("/results/tests").and_then(|x| x.as_array()) {
            let count = |k: &str| v.pointer("/results/summary").map_or(0, |s| number(s, k));
            return Some(json_results(
                "ctrf",
                tests,
                ("name", "filePath"),
                count("failed"),
                count("tests"),
            ));
        }
        if let Some(ex) = v.get("examples").and_then(|x| x.as_array()) {
            let count = |k: &str| v.get("summary").map_or(0, |s| number(s, k));
            let mut p = json_results(
                "rspec-json",
                ex,
                ("description", "file_path"),
                count("failure_count"),
                count("example_count"),
            );
            // A file that could not be loaded: its examples are missing.
            let outside = count("errors_outside_of_examples_count");
            if outside > 0 {
                p.contradiction = Some(format!("{outside} error(s) occurred outside its examples"));
            }
            return Some(p);
        }
        return None;
    }
    if t.contains("<UnitTestResult") || t.contains("<TestRun") {
        return Some(parse_trx(t));
    }
    if t.contains("<testcase") || t.contains("<testsuite") {
        return Some(parse_junit(t));
    }
    None
}

fn number(v: &serde_json::Value, key: &str) -> u64 {
    v.get(key).and_then(|n| n.as_u64()).unwrap_or(0)
}

/// CTRF and RSpec: a list of objects with a name, a status and a file.
fn json_results(
    format: &'static str,
    list: &[serde_json::Value],
    (name_key, file_key): (&str, &str),
    failed: u64,
    total: u64,
) -> Parsed {
    let text =
        |t: &serde_json::Value, k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let mut results = Vec::new();
    let mut listed_failed = 0;
    for t in list {
        let outcome = match t.get("status").and_then(|s| s.as_str()) {
            Some("passed") => Outcome::Passed,
            Some("failed") => {
                listed_failed += 1;
                Outcome::Failed
            }
            Some(_) => Outcome::Ignored,
            None => continue,
        };
        let name = text(t, name_key).unwrap_or_default().trim().to_string();
        if !name.is_empty() {
            results.push((name, outcome, text(t, file_key)));
        }
    }
    let listed = list.len() as u64;
    Parsed::new(format, results, listed, listed_failed, failed, total)
}

fn count_attr(tag: &str, name: &str) -> u64 {
    attr(tag, name)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// `<UnitTestResult testName="Ns.Class.Method(1)" outcome="Passed">`.
fn parse_trx(text: &str) -> Parsed {
    let mut results = Vec::new();
    let (mut listed, mut listed_failed, mut failed, mut total) = (0, 0, 0, 0);
    let mut summary = None;
    let read = results_xml::read(text, &mut |e| match e {
        Event::Open("UnitTestResult", tag) => {
            listed += 1;
            let outcome = match attr(tag, "outcome").as_deref() {
                Some("Passed") | Some("Warning") => Outcome::Passed,
                Some("Failed") | Some("Error") | Some("Timeout") | Some("Aborted") => {
                    listed_failed += 1;
                    Outcome::Failed
                }
                // `PassedButRunAborted` among them: that run has no result.
                _ => Outcome::Ignored,
            };
            let full = attr(tag, "testName").unwrap_or_default();
            let no_args = full.split('(').next().unwrap_or(&full).trim();
            let leaf = no_args.rsplit('.').next().unwrap_or(no_args).trim();
            if !leaf.is_empty() {
                results.push((leaf.to_string(), outcome, None));
            }
        }
        Event::Open("Counters", tag) => {
            total = count_attr(tag, "total");
            failed = ["failed", "error", "timeout", "aborted"]
                .iter()
                .map(|k| count_attr(tag, k))
                .fold(0, u64::saturating_add);
        }
        Event::Open("ResultSummary", tag) => summary = attr(tag, "outcome"),
        _ => {}
    });
    let mut p = Parsed::new("trx", results, listed, listed_failed, failed, total);
    if let Some(s) = summary
        && matches!(s.as_str(), "Failed" | "Error" | "Timeout" | "Aborted")
        && listed_failed == 0
    {
        p.contradiction = Some(format!("the run ended as `{s}` and no test failed"));
    }
    if let Err(e) = read {
        p.contradiction = Some(e);
    }
    p
}

/// `<testcase name="adds()" classname="CalcTest">` with a `<failure>`,
/// `<error>` or `<skipped>` child, or none (passed). A suite's own counts
/// and errors must agree with the cases below it.
fn parse_junit(text: &str) -> Parsed {
    struct Suite {
        failed: u64,
        total: u64,
        cases_before: u64,
        failures_before: u64,
    }
    struct Case {
        name: String,
        file: Option<String>,
        outcome: Outcome,
        failures: u64,
    }
    let mut results = Vec::new();
    let mut suites: Vec<Suite> = Vec::new();
    let mut case: Option<Case> = None;
    let mut path: Vec<&str> = Vec::new();
    let (mut cases, mut failures) = (0u64, 0u64);
    let mut contradiction = None;
    let mut short = None;
    let read = results_xml::read(text, &mut |e| match e {
        Event::Open(name, tag) => {
            let parent = path.last().copied();
            path.push(name);
            match name {
                "testsuite" | "testsuites" => suites.push(Suite {
                    failed: count_attr(tag, "failures").saturating_add(count_attr(tag, "errors")),
                    total: count_attr(tag, "tests"),
                    cases_before: cases,
                    failures_before: failures,
                }),
                "testcase" if case.is_none() => {
                    cases += 1;
                    let said = attr(tag, "status").or_else(|| attr(tag, "result"));
                    let outcome = match said.unwrap_or_default().to_ascii_lowercase().as_str() {
                        "failed" | "failure" | "fail" | "error" | "errored" | "broken" => {
                            Outcome::Failed
                        }
                        // GoogleTest: a disabled test is `notrun`.
                        "skipped" | "notrun" | "disabled" | "ignored" | "pending" => {
                            Outcome::Ignored
                        }
                        _ => Outcome::Passed,
                    };
                    case = Some(Case {
                        name: junit_name(&attr(tag, "name").unwrap_or_default()),
                        file: attr(tag, "file"),
                        outcome,
                        failures: 0,
                    });
                }
                "failure" | "error" if parent == Some("testcase") => {
                    if let Some(c) = &mut case {
                        c.outcome = Outcome::Failed;
                        c.failures += 1;
                    }
                }
                "failure" | "error" if matches!(parent, Some("testsuite" | "testsuites")) => {
                    contradiction = Some("a suite reports an error outside its tests".to_string());
                }
                "skipped" if parent == Some("testcase") => {
                    if let Some(c) = &mut case
                        && c.outcome == Outcome::Passed
                    {
                        c.outcome = Outcome::Ignored;
                    }
                }
                _ => {}
            }
        }
        Event::Close(name) => {
            path.pop();
            match name {
                "testcase" if !path.contains(&"testcase") => {
                    let Some(c) = case.take() else { return };
                    if c.outcome == Outcome::Failed {
                        failures += c.failures.max(1);
                    }
                    if !c.name.is_empty() {
                        results.push((c.name, c.outcome, c.file));
                    }
                }
                "testsuite" | "testsuites" => {
                    let Some(s) = suites.pop() else { return };
                    let (listed, failed) = (cases - s.cases_before, failures - s.failures_before);
                    if s.failed > failed {
                        contradiction = Some(format!(
                            "it counts {} failure(s) and lists {failed}",
                            s.failed
                        ));
                    }
                    if s.total > listed {
                        short = Some((listed, s.total));
                    }
                }
                _ => {}
            }
        }
    });
    Parsed {
        format: "junit-xml",
        results,
        contradiction: read.err().or(contradiction),
        short,
    }
}

/// JUnit Platform names methods `adds()`, repetitions `adds()[1]` and
/// parameterised ones `param(int)[1]`; a `(` inside pytest's
/// `test_x[a(1)]` parameters is not a signature.
fn junit_name(name: &str) -> String {
    let n = name.trim();
    match n.find('(') {
        Some(i) if n.find('[').is_none_or(|b| i < b) => n[..i].trim_end().to_string(),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observed::Observation;

    fn observed(text: &str) -> (&'static str, ObservedTests) {
        let p = parse(text).expect("recognised");
        assert_eq!((&p.contradiction, p.short), (&None, None));
        let (f, r) = (p.format, p.results);
        let mut o = ObservedTests {
            formats: vec![f.into()],
            complete: true,
            passed: vec![],
            failed: vec![],
            ignored: vec![],
            located: vec![],
        };
        for (n, out, _) in r {
            match out {
                Outcome::Passed => o.passed.push(n),
                Outcome::Failed => o.failed.push(n),
                Outcome::Ignored => o.ignored.push(n),
            }
        }
        (f, o)
    }

    #[test]
    fn junit_xml_reads_outcomes_and_junit5_names() {
        let (f, o) = observed(
            r#"<?xml version="1.0"?><testsuites><testsuite name="CalcTest">
<testcase name="adds()" classname="CalcTest" time="0.01"/>
<testcase name="divides()" classname="CalcTest"><failure message="x">boom</failure></testcase>
<testcase name="slow()" classname="CalcTest"><skipped/></testcase>
<testcase name="a &amp; b" classname="X"></testcase>
</testsuite></testsuites>"#,
        );
        assert_eq!(f, "junit-xml");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("divides"), Observation::Failed);
        assert_eq!(o.observe("slow"), Observation::Ignored);
        assert_eq!(o.observe("a & b"), Observation::Passed);
    }

    #[test]
    fn trx_ctrf_and_rspec_are_read() {
        let (f, o) = observed(
            r#"<TestRun><Results>
<UnitTestResult testName="Billing.Tests.CalcTests.Adds" outcome="Passed" />
<UnitTestResult testName="Billing.Tests.CalcTests.Param(v: 1)" outcome="Failed"></UnitTestResult>
<UnitTestResult testName="Billing.Tests.CalcTests.Skipped" outcome="NotExecuted" />
</Results></TestRun>"#,
        );
        assert_eq!(f, "trx");
        assert_eq!(o.observe("Adds"), Observation::Passed);
        assert_eq!(o.observe("Param"), Observation::Failed);
        assert_eq!(o.observe("Skipped"), Observation::Ignored);

        let (f, o) = observed(
            r#"{"results":{"tool":{"name":"jest"},"tests":[{"name":"adds","status":"passed"},{"name":"divides","status":"failed"},{"name":"later","status":"skipped"}]}}"#,
        );
        assert_eq!(f, "ctrf");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("divides"), Observation::Failed);
        assert_eq!(o.observe("later"), Observation::Ignored);

        let (f, o) = observed(
            r#"{"version":"3.13","examples":[{"description":"adds","full_description":"Calc adds","status":"passed"},{"description":"later","status":"pending"}]}"#,
        );
        assert_eq!(f, "rspec-json");
        assert_eq!(o.observe("adds"), Observation::Passed);
        assert_eq!(o.observe("later"), Observation::Ignored);
    }

    #[test]
    fn unrecognised_content_is_not_a_result() {
        assert!(parse("{\"tests\": 3}").is_none());
        assert!(parse("<html></html>").is_none());
        assert!(parse("not json").is_none());
    }

    #[test]
    fn stale_files_are_refused_and_fresh_ones_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("out");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(
            p.join("old.xml"),
            r#"<testsuite><testcase name="adds"/></testsuite>"#,
        )
        .unwrap();
        // A run that started after the file was written refuses it.
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        let got = import(dir.path(), &["out/*.xml".into()], later);
        assert!(got.observed.is_none());
        assert!(
            got.refused.iter().any(|r| r.contains("stale")),
            "{:?}",
            got.refused
        );
        // A run that started before it reads it.
        let earlier = SystemTime::now() - std::time::Duration::from_secs(5);
        let got = import(dir.path(), &["out/*.xml".into()], earlier);
        let obs = got.observed.expect("fresh file read");
        assert_eq!(obs.observe("adds"), Observation::Passed);
        assert_eq!(obs.formats, vec!["junit-xml"]);
    }

    #[test]
    fn merge_unions_sources() {
        let a = ObservedTests {
            formats: vec!["libtest".into()],
            complete: false,
            passed: vec!["a".into()],
            failed: vec![],
            ignored: vec![],
            located: vec![],
        };
        let b = ObservedTests {
            formats: vec!["junit-xml".into()],
            complete: true,
            passed: vec!["b".into()],
            failed: vec!["c".into()],
            ignored: vec![],
            located: vec![],
        };
        let m = merge(Some(a), Some(b)).unwrap();
        assert_eq!(m.formats, vec!["junit-xml", "libtest"]);
        assert!(m.complete);
        assert_eq!(m.passed, vec!["a", "b"]);
        assert_eq!(m.failed, vec!["c"]);
    }
}
