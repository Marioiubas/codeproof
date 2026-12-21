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
            Some((format, results)) => {
                formats.insert(format);
                for (name, outcome, file) in results {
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

/// Recognises the format by content and reads it.
fn parse(text: &str) -> Option<(&'static str, Results)> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(t).ok()?;
        if let Some(tests) = v.pointer("/results/tests").and_then(|x| x.as_array()) {
            return Some(("ctrf", parse_ctrf(tests)));
        }
        if let Some(ex) = v.get("examples").and_then(|x| x.as_array()) {
            return Some(("rspec-json", parse_rspec(ex)));
        }
        return None;
    }
    if t.contains("<UnitTestResult") || t.contains("<TestRun") {
        return Some(("trx", parse_trx(t)));
    }
    if t.contains("<testcase") || t.contains("<testsuite") {
        return Some(("junit-xml", parse_junit(t)));
    }
    None
}

fn parse_ctrf(tests: &[serde_json::Value]) -> Results {
    tests
        .iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?.trim().to_string();
            let outcome = match t.get("status")?.as_str()? {
                "passed" => Outcome::Passed,
                "failed" => Outcome::Failed,
                _ => Outcome::Ignored,
            };
            let file = t
                .get("filePath")
                .and_then(|f| f.as_str())
                .map(str::to_string);
            (!name.is_empty()).then_some((name, outcome, file))
        })
        .collect()
}

fn parse_rspec(examples: &[serde_json::Value]) -> Results {
    examples
        .iter()
        .filter_map(|e| {
            let name = e.get("description")?.as_str()?.trim().to_string();
            let outcome = match e.get("status")?.as_str()? {
                "passed" => Outcome::Passed,
                "failed" => Outcome::Failed,
                _ => Outcome::Ignored,
            };
            let file = e
                .get("file_path")
                .and_then(|f| f.as_str())
                .map(str::to_string);
            (!name.is_empty()).then_some((name, outcome, file))
        })
        .collect()
}

/// `<UnitTestResult testName="Ns.Class.Method(1)" outcome="Passed">`.
fn parse_trx(text: &str) -> Results {
    let mut out = Vec::new();
    for (tag, _) in elements(text, "UnitTestResult") {
        let Some(full) = attr(tag, "testName") else {
            continue;
        };
        let outcome = match attr(tag, "outcome").as_deref() {
            Some("Passed") | Some("PassedButRunAborted") | Some("Warning") => Outcome::Passed,
            Some("Failed") | Some("Error") | Some("Timeout") | Some("Aborted") => Outcome::Failed,
            _ => Outcome::Ignored,
        };
        let no_args = full.split('(').next().unwrap_or(&full).trim();
        let leaf = no_args.rsplit('.').next().unwrap_or(no_args).trim();
        if !leaf.is_empty() {
            out.push((leaf.to_string(), outcome, None));
        }
    }
    out
}

/// `<testcase name="adds()" classname="CalcTest">` with a `<failure>`,
/// `<error>` or `<skipped>` child, or none (passed).
fn parse_junit(text: &str) -> Results {
    let mut out = Vec::new();
    for (tag, body) in elements(text, "testcase") {
        let Some(name) = attr(tag, "name") else {
            continue;
        };
        let outcome = if body.contains("<failure") || body.contains("<error") {
            Outcome::Failed
        } else if body.contains("<skipped") {
            Outcome::Ignored
        } else {
            Outcome::Passed
        };
        // JUnit Platform names methods `adds()`, repetitions `adds()[1]`
        // and parameterised ones `param(int)[1]`; a `(` inside pytest's
        // `test_x[a(1)]` parameters is not a signature.
        let mut n = name.trim();
        if let Some(i) = n.find('(')
            && n.find('[').is_none_or(|b| i < b)
        {
            n = n[..i].trim_end();
        }
        let file = attr(tag, "file");
        if !n.is_empty() {
            out.push((n.to_string(), outcome, file));
        }
    }
    out
}

/// Each `<name …>` element: its start tag and its content (empty for a
/// self-closing tag).
fn elements<'a>(text: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        // `<testcase` must not match `<testcases`.
        if !after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            rest = after;
            continue;
        }
        let Some(end) = tag_end(after) else { break };
        let tag = &after[..end];
        let after_tag = &after[end + 1..];
        if tag.trim_end().ends_with('/') {
            out.push((tag, ""));
            rest = after_tag;
        } else {
            let body_end = after_tag.find(&close).unwrap_or(after_tag.len());
            out.push((tag, &after_tag[..body_end]));
            rest = &after_tag[body_end..];
        }
    }
    out
}

/// The `>` that ends a start tag, skipping quoted attribute values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => return Some(i),
            None => {}
        }
    }
    None
}

/// An attribute's value, with XML entities decoded.
fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let i = rest.find(name)?;
        let before_ok = i == 0 || rest[..i].ends_with(|c: char| c.is_whitespace());
        let after = rest[i + name.len()..].trim_start();
        if before_ok && let Some(v) = after.strip_prefix('=') {
            let v = v.trim_start();
            let q = v.chars().next()?;
            if q != '"' && q != '\'' {
                return None;
            }
            let end = v[1..].find(q)?;
            return Some(unescape(&v[1..1 + end]));
        }
        rest = &rest[i + name.len()..];
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observed::Observation;

    fn observed(text: &str) -> (&'static str, ObservedTests) {
        let (f, r) = parse(text).expect("recognised");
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
