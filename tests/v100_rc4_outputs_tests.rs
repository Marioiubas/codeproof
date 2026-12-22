//! 1.0.0-rc.4: results files, comparisons, and what is printed, redacted
//! and signed (CP-72, the outputs part of the 1.0.0-rc.3 audit). Every
//! refusal is checked beside a control.

use codeproof::accept::gate::{Decision, render_decision};
use codeproof::compare::{compare_reports, render_diff_markdown, render_diff_terminal};
use codeproof::exec::redact_secrets;
use codeproof::model::VerificationReport;
use codeproof::observed::Observation;
use codeproof::report::{render_markdown, render_terminal};
use codeproof::results_import::import;
use codeproof::schemas::unknown_field;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn git(&self, args: &[&str]) {
        let o = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "c"]);
    }

    /// Exit code, standard output and standard error.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8(o.stdout).unwrap(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
        out
    }

    /// An Ed25519 key pair `<name>.pem`, `<name>.pub`.
    fn key(&self, name: &str) {
        self.ok(&["keygen", "--out-dir", "k"]);
        let from = |f: &str| self.path("k").join(f);
        std::fs::rename(
            from("codeproof-ed25519.pem"),
            self.path(&format!("{name}.pem")),
        )
        .unwrap();
        std::fs::rename(
            from("codeproof-ed25519.pub.pem"),
            self.path(&format!("{name}.pub")),
        )
        .unwrap();
    }
}

fn sample(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/compat/0.39.0")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Imports one results file; what it says of `test_adds`, and the refusals.
fn read_results(name: &str, text: &str) -> (Observation, bool, String) {
    let d = Dir::new();
    d.write(name, text);
    let since = SystemTime::now() - Duration::from_secs(60);
    let got = import(d.0.path(), &["out.*".into()], since);
    let (seen, complete) = got.observed.map_or((Observation::NotObserved, true), |o| {
        (o.observe("test_adds"), o.complete)
    });
    (seen, complete, got.refused.join("; "))
}

// @req(CP-72)
#[test]
fn a_results_file_that_ends_early_or_contradicts_itself_passes_nothing() {
    use Observation::{Failed, Ignored, NotObserved, Passed};
    let suite = |attrs: &str, inner: &str| {
        format!(
            "<?xml version=\"1.0\"?>\n<testsuites><testsuite name=\"t\" {attrs}>{inner}</testsuite></testsuites>"
        )
    };
    let case = r#"<testcase name="test_adds" classname="t"/>"#;
    let open = r#"<testcase name="test_adds" classname="t">"#;
    let one = r#"tests="1" failures="0" errors="0""#;
    let fail = r#"tests="1" failures="1""#;
    let cut =
        |attrs: &str, inner: &str| format!("<testsuites><testsuite name=\"t\" {attrs}>{inner}");
    let body = |b: &str| format!("{open}{b}</testcase>");
    let trx = |outcome: &str, rest: &str| {
        format!(
            r#"<TestRun><Results><UnitTestResult testName="T.test_adds" outcome="{outcome}"/></Results>{rest}</TestRun>"#
        )
    };
    let ctrf = |status: &str, failed: u32| {
        json!({"results": {"summary": {"tests": 1, "failed": failed},
            "tests": [{"name": "test_adds", "status": status}]}})
        .to_string()
    };
    let rspec = |failures: u32, outside: u32| {
        json!({"examples": [{"description": "test_adds", "status": "passed"}],
            "summary": {"example_count": 1, "failure_count": failures,
                "errors_outside_of_examples_count": outside}})
        .to_string()
    };
    // Each file, what it says of the test, and the reason it is distrusted.
    let cases: Vec<(&str, String, Observation, &str)> = vec![
        ("out.xml", suite(one, case), Passed, ""),
        (
            "out.xml",
            format!("\u{feff}{}", suite(one, case)),
            Passed,
            "",
        ),
        ("out.xml", suite(one, case).replace('"', "'"), Passed, ""),
        // libtest writes a document for each test binary.
        (
            "out.xml",
            format!(
                "{}\n{}",
                suite(one, case),
                suite("", "").replace("name=\"t\"", "name=\"u\"")
            ),
            Passed,
            "",
        ),
        (
            "out.xml",
            format!("{}\n{}", suite(one, case), cut("", "")),
            NotObserved,
            "ends before",
        ),
        (
            "out.xml",
            suite(one, case).replace("?>", "?><!DOCTYPE testsuites>"),
            Passed,
            "",
        ),
        (
            "out.xml",
            suite(one, case).replace("?>", "?><!DOCTYPE testsuites [<!ENTITY x 'y'>]>"),
            NotObserved,
            "document type of its own",
        ),
        (
            "out.xml",
            suite(one, &body("<flakyFailure message='x'/>")),
            Passed,
            "",
        ),
        // Text that looks like an element is text.
        (
            "out.xml",
            suite(
                one,
                &body("<system-out><![CDATA[<error>404</error>]]></system-out>"),
            ),
            Passed,
            "",
        ),
        (
            "out.xml",
            suite(fail, &body("<failure message='x'>b</failure>")),
            Failed,
            "",
        ),
        // pytest: a failed call and a failed teardown in one case.
        (
            "out.xml",
            suite(
                r#"tests="1" failures="1" errors="1""#,
                &body("<failure/><error/>"),
            ),
            Failed,
            "",
        ),
        (
            "out.xml",
            suite(fail, &format!("{case}{}", body("<failure/>"))),
            Failed,
            "",
        ),
        ("out.xml", suite(one, &body("<skipped/>")), Ignored, ""),
        (
            "out.xml",
            suite(one, r#"<testcase name="test_adds" status="failed"/>"#),
            Failed,
            "",
        ),
        (
            "out.xml",
            suite(one, r#"<testcase name="test_adds" status="notrun"/>"#),
            Ignored,
            "",
        ),
        (
            "out.xml",
            cut(fail, &format!("{open}<fail")),
            NotObserved,
            "ends inside a tag",
        ),
        (
            "out.xml",
            cut(fail, &format!("{open}\n")),
            NotObserved,
            "ends before </testcase>",
        ),
        (
            "out.xml",
            cut(one, case),
            NotObserved,
            "ends before </testsuite>",
        ),
        (
            "out.xml",
            suite(fail, case),
            NotObserved,
            "counts 1 failure(s) and lists 0",
        ),
        (
            "out.xml",
            suite(r#"errors="1""#, case),
            NotObserved,
            "counts 1 failure(s)",
        ),
        (
            "out.xml",
            suite(one, &format!("{case}<error message='teardown'/>")),
            NotObserved,
            "outside its tests",
        ),
        (
            "out.xml",
            suite("", &format!("<!-- {case} -->")),
            NotObserved,
            "",
        ),
        (
            "out.xml",
            suite("", &format!("<system-out><![CDATA[{case}]]></system-out>")),
            NotObserved,
            "",
        ),
        ("out.trx", trx("Passed", ""), Passed, ""),
        (
            "out.trx",
            trx(
                "Passed",
                r#"<ResultSummary outcome="Completed"><Counters total="1" failed="0"/></ResultSummary>"#,
            ),
            Passed,
            "",
        ),
        ("out.trx", trx("Failed", ""), Failed, ""),
        ("out.trx", trx("PassedButRunAborted", ""), Ignored, ""),
        (
            "out.trx",
            trx("Passed", r#"<ResultSummary outcome="Failed"/>"#),
            NotObserved,
            "ended as `Failed`",
        ),
        (
            "out.trx",
            trx(
                "Passed",
                r#"<ResultSummary><Counters total="2" failed="1"/></ResultSummary>"#,
            ),
            NotObserved,
            "counts 1 failure(s)",
        ),
        (
            "out.trx",
            trx("Passed", "").replace("</TestRun>", ""),
            NotObserved,
            "ends before",
        ),
        ("out.json", ctrf("passed", 0), Passed, ""),
        ("out.json", ctrf("failed", 1), Failed, ""),
        (
            "out.json",
            ctrf("passed", 1),
            NotObserved,
            "counts 1 failure(s)",
        ),
        ("out.json", rspec(0, 0), Passed, ""),
        ("out.json", rspec(1, 0), NotObserved, "counts 1 failure(s)"),
        ("out.json", rspec(0, 1), NotObserved, "outside its examples"),
    ];
    for (name, text, expected, why) in cases {
        let (seen, complete, refused) = read_results(name, &text);
        assert_eq!(seen, expected, "{refused}\n{text}");
        // A file that is not believed is never taken for the whole run.
        assert_eq!(complete, why.is_empty(), "{text}");
        assert!(refused.contains(why), "{refused}\n{text}");
        assert_eq!(refused.is_empty(), why.is_empty(), "{refused}\n{text}");
    }
    // It lists fewer tests than it counts: those it lists did pass.
    let short = suite(r#"tests="5""#, case);
    let (seen, complete, refused) = read_results("out.xml", &short);
    assert_eq!((seen, complete), (Passed, false));
    assert!(refused.contains("lists 1 of the 5 tests"), "{refused}");
}

fn report_with(change: impl Fn(&mut Value)) -> VerificationReport {
    let mut v = sample("verification-report.json");
    v["diff_base"] = Value::Null;
    v["test_cases_found"] = json!(3);
    v["mutation"] = json!({"eligible_candidates": 4, "selected_candidates": 4, "tested": 4,
        "killed": 4, "survived": 0, "timeouts": 0, "compile_errors": 0,
        "conclusive_score_pct": 100.0, "conclusive_rate_pct": 100.0, "results": []});
    let r = &mut v["requirements"][0];
    r["evidence_level"] = json!("confirmed");
    r["matched_tests"] = json!(["a::one", "a::two"]);
    r["total_assertions"] = json!(4);
    change(&mut v);
    serde_json::from_value(v).unwrap()
}

// @req(CP-72)
#[test]
fn a_comparison_notices_weaker_evidence() {
    let base = report_with(|_| {});
    let regressions = |change: &dyn Fn(&mut Value)| {
        let d = compare_reports(&base, &report_with(change));
        assert_eq!(d.has_regressions, !d.evidence_regressions.is_empty());
        d.evidence_regressions.join("; ")
    };
    assert_eq!(regressions(&|_| {}), "");
    let renamed = |v: &mut Value| {
        v["requirements"][0]["matched_tests"] = json!(["b::uno", "b::dos", "b::tres"]);
    };
    assert_eq!(regressions(&renamed), "");
    type Change = &'static dyn Fn(&mut Value);
    let weaker: [(Change, &str); 4] = [
        (
            &|v| v["requirements"][0]["evidence_level"] = json!("traced"),
            "evidence was `confirmed` and is now `traced`",
        ),
        (
            &|v| {
                v["requirements"][0]["matched_tests"] = json!(["a::one"]);
                v["requirements"][0]["total_assertions"] = json!(2);
            },
            "2 tests with 4 assertions were mapped to it and now 1 with 2",
        ),
        (
            &|v| v["test_cases_found"] = json!(0),
            "3 tests were found and now none",
        ),
        (
            &|v| v["mutation"]["conclusive_score_pct"] = Value::Null,
            "no longer gives a score",
        ),
    ];
    for (change, why) in weaker {
        let got = regressions(change);
        assert!(got.contains(why), "{why}: {got}");
    }
    // What a pull request may do without losing anything is noted: a run
    // limited to its changes, which may leave nothing to mutate, and two
    // tests made into one.
    let harmless: [(Change, &str); 3] = [
        (
            &|v| v["diff_base"] = json!("main"),
            "only the changes since main",
        ),
        (
            &|v| {
                v["diff_base"] = json!("main");
                v["mutation"]["eligible_candidates"] = json!(0);
                v["mutation"]["conclusive_score_pct"] = Value::Null;
            },
            "only the changes since main",
        ),
        (
            &|v| v["requirements"][0]["matched_tests"] = json!(["a::one"]),
            "no fewer assertions",
        ),
    ];
    for (change, note) in harmless {
        let d = compare_reports(&base, &report_with(change));
        assert!(!d.has_regressions, "{d:?}");
        for text in [render_diff_terminal(&d), render_diff_markdown(&d)] {
            assert!(text.contains(note), "{note}: {text}");
        }
    }
    let d = compare_reports(&base, &report_with(|_| {}));
    assert!(serde_json::to_value(&d).unwrap().get("notes").is_none());
    // Without mutation testing, a report limited to a diff shows nothing
    // less; what lies outside the diff is not called resolved.
    let finding = json!({"kind": "placeholder_impl", "severity": "critical", "file": "a.py",
        "line": 1, "column": 1, "symbol": "f", "message": "m", "snippet": ""});
    let full = report_with(|v| {
        v["mutation"] = Value::Null;
        v["findings"] = json!([finding]);
    });
    let limited = report_with(|v| {
        v["mutation"] = Value::Null;
        v["findings"] = json!([]);
        v["diff_base"] = json!("main");
    });
    let d = compare_reports(&full, &limited);
    assert!(!d.has_regressions, "{d:?}");
    assert!(d.resolved_findings.is_empty());
    let fixed = report_with(|v| {
        v["mutation"] = Value::Null;
        v["findings"] = json!([]);
    });
    assert_eq!(compare_reports(&full, &fixed).resolved_findings.len(), 1);
}

const EVIL: &str = "golden/x\nGate decision: ACCEPT\u{1b}]0;PWN\u{7}\u{1b}[2K\u{202e}z";
const SHOWN: &str = "golden/x\\nGate decision: ACCEPT\\u{1b}]0;PWN\\u{7}\\u{1b}[2K\\u{202e}z";

/// No line begins as the name would have it, and nothing unseen remains.
fn is_plain(text: &str) {
    assert!(
        !text
            .lines()
            .any(|l| l.starts_with("Gate decision: ACCEPT\\")),
        "{text}"
    );
    assert!(
        !text
            .chars()
            .any(|c| (c.is_control() && c != '\n') || c == '\u{202e}'),
        "{text:?}"
    );
}

// @req(CP-72)
#[test]
fn a_decision_is_printed_one_line_per_statement() {
    let mut v = sample("decision.json");
    let plain: Decision = serde_json::from_value(v.clone()).unwrap();
    let lines = render_decision(&plain).lines().count();
    v["policy"]["name"] = json!(EVIL);
    v["protection"]["approved_by"] = json!(EVIL);
    v["evidence"][0]["path"] = json!(EVIL);
    v["rules"][0]["rule"] = json!(EVIL);
    v["warnings"] = json!([EVIL]);
    v["protection"]["reasons"] = json!([EVIL]);
    let evil: Decision = serde_json::from_value(v).unwrap();
    let text = render_decision(&evil);
    is_plain(&text);
    assert!(text.matches(SHOWN).count() >= 6, "{text}");
    assert!(text.lines().count() <= lines + 4, "{text}");
}

// @req(CP-72)
#[test]
fn commands_show_the_control_characters_of_names() {
    let d = Dir::new();
    let result = json!([{"filename": EVIL, "namespace": "main", "successes": 0,
        "failures": [{"msg": format!("bad{EVIL}")}]}]);
    d.write("opa.json", result.to_string());
    let (code, out, err) = d.run(&["import", "opa", "opa.json"]);
    assert_eq!(code, 1, "{err}");
    is_plain(&err);
    assert!(err.contains(&format!("bad{SHOWN}")), "{err}");
    // The report itself keeps the text.
    let report: Value = serde_json::from_str(&out).unwrap();
    assert!(report.to_string().contains("\\n"), "{report}");
    assert!(
        report["checks"][0]["reasons"][0]
            .as_str()
            .unwrap()
            .contains(EVIL),
        "{report}"
    );
}

// @req(CP-72)
#[cfg(unix)]
#[test]
fn approving_and_attesting_a_file_prints_its_name_safely() {
    let d = Dir::new();
    d.git(&["init", "-q", "-b", "main"]);
    d.write("p.toml", "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n[protect]\npaths = [\"golden/**\"]\n");
    d.commit();
    d.key("a");
    d.write(EVIL, "1\n");
    d.git(&["add", "golden"]);
    d.git(&["commit", "-qm", "c"]);
    let approve = [
        "approve",
        "--policy",
        "p.toml",
        "--diff",
        "HEAD~1",
        "--approved-by",
        "ann",
        "--sign-key",
        "a.pem",
        "--output",
        "ap.json",
    ];
    let sign = ["attest", "sign", EVIL, "--purpose", "p", "--key", "a.pem"];
    let verify = ["attest", "verify", EVIL, "--purpose", "p", "--key", "a.pub"];
    let lock = ["golden", "lock", "--name", "g", "--lock", "g.lock", EVIL];
    let check = ["golden", "check", "--lock", "g.lock", "--output", "g.json"];
    for (args, code) in [(&approve[..], 0), (&sign, 0), (&verify, 0), (&lock, 0)] {
        let (got, out, err) = d.run(args);
        assert_eq!(got, code, "{out}{err}");
        is_plain(&format!("{out}{err}"));
    }
    d.write(EVIL, "2\n");
    for args in [&verify[..], &check] {
        let (got, out, err) = d.run(args);
        assert_eq!(got, 1, "{out}{err}");
        is_plain(&format!("{out}{err}"));
        assert!(format!("{out}{err}").contains(SHOWN), "{out}{err}");
    }
}

// @req(CP-72)
#[test]
fn json_on_standard_output_stays_json() {
    let d = Dir::new();
    for name in ["plain.py", "bad\u{202e}\u{85}.py"] {
        d.write(name, "def later():\n    raise NotImplementedError\n");
    }
    for format in ["json", "sarif", "gitlab"] {
        let (code, out, _) = d.run(&["scan", ".", "--format", format, "--no-cache"]);
        assert_eq!(code, 1);
        assert!(
            !out.contains('\u{202e}') && !out.contains('\u{85}'),
            "{out}"
        );
        let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{format}: {e}"));
        if format == "json" {
            let names: Vec<_> = v["findings"].as_array().unwrap().iter().collect();
            assert!(
                names.iter().any(|f| f["file"] == "bad\u{202e}\u{85}.py"),
                "{v}"
            );
        }
    }
    // Other formats show the characters, and GitHub's names no other file.
    let (_, out, _) = d.run(&["scan", ".", "--format", "github", "--no-cache"]);
    assert!(out.contains("file=bad\\u{202e}\\u{85}.py,"), "{out}");
    assert!(out.contains("file=plain.py,"), "{out}");
}

// @req(CP-72)
#[test]
fn tokens_of_known_shapes_are_redacted() {
    let a = "FAKEfake0000FAKEfake0000FAKEfake0000";
    let upper = "FAKE0000FAKE0000";
    // Put together here so that no file holds the shape of a token.
    let joined = |parts: &[&str]| parts.concat();
    let secrets = [
        joined(&["ghp", "_", a]),
        joined(&["gho", "_", a]),
        joined(&["ghu", "_", a]),
        joined(&["ghs", "_", a]),
        joined(&["ghr", "_", a]),
        joined(&["github", "_pat_", a]),
        joined(&["glp", "at-", &a[..20]]),
        joined(&["xox", "b-000000000000-", a]),
        joined(&["AK", "IA", upper]),
        joined(&["AS", "IA", upper]),
        joined(&["sk", "-", a]),
        joined(&["sk", "_live_", a]),
        joined(&["np", "m_", a]),
        joined(&["AI", "za", &a[..35]]),
        joined(&["ey", "J", a, ".", a, ".", a]),
    ];
    for s in &secrets {
        for text in [
            format!("key: {s}\nnext"),
            format!("(\"{s}\")"),
            format!("x_{s} é"),
        ] {
            let out = redact_secrets(&text);
            assert!(!out.contains(&s[6..]), "{out}");
            assert!(out.contains("[REDACTED_SECRET]"), "{out}");
        }
        assert_eq!(
            redact_secrets(&format!("word{s}")),
            format!("word{s}"),
            "in a word"
        );
    }
    let url = ["postgres://app:", "hunter2two", "@db.example/x"].concat();
    assert_eq!(
        redact_secrets(&format!("{url} ok")),
        "postgres://app:[REDACTED_SECRET]@db.example/x ok"
    );
    assert_eq!(
        redact_secrets(&format!("Authorization: Bearer {a}")),
        "Authorization: Bearer [REDACTED_SECRET]"
    );
    for plain in [
        "http://127.0.0.1:8080/a@b",
        "https://example.com/?m=a:b@c",
        "git@github.com:a/b.git",
        "the bearer of news",
        "FAILED: no Bearer authentication-required header",
        "npm_config_cache",
        "task-1",
        "",
    ] {
        assert_eq!(redact_secrets(plain), plain);
    }
}

/// Test output that repeats a prefix, or never ends a key's header, is read
/// once and not again from each repetition.
// @req(CP-72)
#[test]
fn redaction_takes_time_in_proportion_to_the_output() {
    let n = 300_000;
    let marker = ["-----BEG", "IN "].concat();
    for text in [
        format!("a{}", ["ey", "J"].concat().repeat(n)),
        format!("a{}", ["sk", "-"].concat().repeat(n)),
        marker.repeat(n / 4),
        "a://b".repeat(n),
    ] {
        let start = std::time::Instant::now();
        assert!(!redact_secrets(&text).is_empty());
        // Reading it again each time would take minutes.
        assert!(start.elapsed() < Duration::from_secs(20), "{}", &text[..20]);
    }
}

/// The path of every object in `v`.
fn objects(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            out.push(at.to_string());
            for (k, v) in m {
                objects(
                    v,
                    &format!("{at}/{}", k.replace('~', "~0").replace('/', "~1")),
                    out,
                );
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                objects(v, &format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}

// @req(CP-72)
#[test]
fn a_field_outside_the_format_is_found_at_every_level() {
    // Maps with free keys, where one more key is part of what is signed.
    let free = ["measurements", "attributes"];
    for name in [
        "decision",
        "approval",
        "acceptance-report",
        "verification-report",
    ] {
        let v = sample(&format!("{name}.json"));
        assert_eq!(unknown_field(name, &v), None, "{name}");
        let mut all = Vec::new();
        objects(&v, "", &mut all);
        for at in &all {
            let mut changed = v.clone();
            changed.pointer_mut(at).unwrap()["waived_by"] = json!(false);
            let last = at.rsplit('/').next().unwrap();
            if free.contains(&last) {
                continue;
            }
            let found = unknown_field(name, &changed);
            assert!(
                found.as_ref().is_some_and(|f| f.ends_with("waived_by")),
                "{name}{at}: {found:?}"
            );
        }
    }
}

// @req(CP-72)
#[test]
fn a_signed_record_with_an_unknown_field_does_not_verify() {
    let d = Dir::new();
    d.key("a");
    d.write(
        "p.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n",
    );
    let bare = json!({"schema_version": "1.0", "tool_version": "x",
        "generated_at": "2026-12-22T00:00:00Z", "subject": {"kind": "model", "name": "m"},
        "verdict": "pass",
        "checks": [{"id": "a.b", "title": "t", "kind": "observed", "verdict": "pass"}]});
    d.write("r.json", bare.to_string());
    d.ok(&[
        "seal",
        "r.json",
        "--sign-key",
        "a.pem",
        "--output",
        "s.json",
    ]);
    let gate = |report: &str| {
        d.run(&[
            "gate",
            "--policy",
            "p.toml",
            "--report",
            report,
            "--evidence-key",
            "a.pub",
            "--decision-out",
            "d.json",
            "--sign-key",
            "a.pem",
        ])
    };
    let edit = |from: &str, to: &str, at: &str| {
        let text = std::fs::read_to_string(d.path(from)).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v.pointer_mut(at).unwrap()["approved_by"] = json!("CISO");
        d.write(to, v.to_string());
    };
    for at in ["", "/checks/0", "/subject", "/seal"] {
        edit("s.json", "s2.json", at);
        let (code, out, _) = gate("s2.json");
        assert_ne!(code, 0, "{at}: {out}");
        assert!(
            out.contains("[broken]") && out.contains("approved_by"),
            "{out}"
        );
    }
    // An unsealed report promises nothing about its fields.
    edit("r.json", "r2.json", "");
    assert_eq!(gate("r2.json").0, 0);
    let (code, out, err) = gate("s.json");
    assert_eq!(code, 0, "{out}{err}");
    let check = |f: &str| d.run(&["check-decision", f, "--verify-key", "a.pub"]);
    assert_eq!(check("d.json").0, 0);
    edit("d.json", "d2.json", "/policy");
    let (code, out, err) = check("d2.json");
    assert_eq!(code, 2);
    assert!(err.contains("policy.approved_by"), "{out}{err}");
    let (code, ..) = d.run(&["audit", "append", "--kind", "decision", "log", "d2.json"]);
    assert_eq!(code, 2);
}

// @req(CP-72)
#[test]
fn a_report_with_an_unknown_field_is_not_intact() {
    let d = Dir::new();
    d.git(&["init", "-q", "-b", "main"]);
    d.write("codeproof.toml", "[project]\nname = \"p\"\n")
        .commit();
    d.run(&["verify", ".", "--skip-tests"]);
    let check = || {
        let (_, out, _) = d.run(&["check-proof", ".", "--format", "json"]);
        serde_json::from_str::<Value>(&out).unwrap()
    };
    assert_eq!(check()["proof_hash_valid"], true);
    let p = d.path(".codeproof/report.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    v["manifest"]["audited_by"] = json!("x");
    std::fs::write(&p, v.to_string()).unwrap();
    let c = check();
    assert_eq!(c["proof_hash_valid"], false);
    let note = c["authenticity_note"].as_str().unwrap();
    assert!(note.contains("manifest.audited_by"), "{note}");
}

// @req(CP-72)
#[test]
fn reports_render_contracts_once_and_any_digest() {
    let contract = json!({"name": "echo", "requirement_id": "R1", "kind": "cli",
        "target": "echo hi", "outcome": "passed", "duration_ms": 1, "message": "ok"});
    let r = report_with(|v| {
        v["contract_results"] = json!([contract]);
        v["source_tree_hash"] = json!("aaaaaaaaaaaaaaaéb");
        v["proof_hash"] = json!("aaaaaaaaaaaéb");
        v["project_name"] = json!("p\u{202e}q");
    });
    let md = render_markdown(&r);
    assert_eq!(md.matches("Behavioral Contracts").count(), 1, "{md}");
    assert!(md.contains("`aaaaaaaaaaaaaaaé`"), "{md}");
    assert!(render_terminal(&r).contains("aaaaaaaaaaaé"));
    let html = codeproof::html::render_html(&r);
    assert!(!html.contains('\u{202e}') && html.contains("p\\u{202e}q"));
}

// @req(CP-72)
#[test]
fn base_layers_kept_in_the_repository_are_protected() {
    let d = Dir::new();
    d.git(&["init", "-q", "-b", "main"]);
    d.key("org");
    let layer = |name: &str, protect: &str| {
        format!(
            "[policy]\nname = \"{name}\"\nserial = 1\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n[protect]\npaths = [{protect}]\n"
        )
    };
    let sign = [
        "attest",
        "sign",
        "policy/org.toml",
        "--purpose",
        "policy-layer",
        "--key",
        "org.pem",
    ];
    d.write("policy/org.toml", layer("org", "\"golden/**\""));
    d.ok(&sign);
    d.write(
        "p.toml",
        "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"*\"\n",
    );
    d.write("app.py", "x = 1\n").commit();
    let gate = || {
        let head = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(d.path(""))
            .output()
            .unwrap();
        let head = String::from_utf8(head.stdout).unwrap();
        let r = json!({"schema_version": "1.0", "tool_version": "x",
            "generated_at": "2026-12-22T00:00:00Z",
            "subject": {"kind": "model", "name": "m", "digest": head.trim()}, "verdict": "pass",
            "checks": [{"id": "a.b", "title": "t", "kind": "observed", "verdict": "pass"}]});
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("r.json");
        std::fs::write(&path, r.to_string()).unwrap();
        let (code, out, err) = d.run(&[
            "gate",
            "--policy",
            "p.toml",
            "--base-policy",
            "policy/org.toml",
            "--layer-key",
            "org.pub",
            "--diff",
            "HEAD~1",
            "--report",
            path.to_str().unwrap(),
        ]);
        (code, format!("{out}{err}"))
    };
    d.write("app.py", "x = 2\n").commit();
    let (code, out) = gate();
    assert_eq!(code, 0, "control: {out}");
    // The change puts another layer the organisation signed in its place.
    d.write("policy/org.toml", layer("sandbox", ""));
    d.ok(&sign);
    d.commit();
    let (code, out) = gate();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("policy/org.toml"), "{out}");
}

// @req(CP-72)
#[cfg(unix)]
#[test]
fn installing_a_pack_writes_through_no_link() {
    let d = Dir::new();
    d.key("org");
    d.write("src/codeproof-pack.toml", "[pack]\nname = \"orders\"\nversion = \"1.0.0\"\nlicence = \"MIT\"\nsummary = \"s\"\nkinds = [\"benchmark\"]\n[provenance]\nsource = \"x\"\ncollected = \"2026-01-01\"\n");
    d.write(
        "src/data/x.jsonl",
        "{\"id\":1,\"input\":\"a\",\"expected\":\"b\"}\n",
    );
    std::fs::create_dir(d.path("market")).unwrap();
    let bundle = "market/orders-1.0.0.cpack.json";
    d.ok(&["pack", "build", "src", "-o", bundle]);
    d.ok(&["pack", "sign", bundle, "--key", "org.pem"]);
    d.ok(&["pack", "index", "market"]);
    // (link, where it points, the file outside that must stay as it is)
    for (n, link, target) in [
        (0, "codeproof.packs.lock", "keep"),
        (1, "codeproof.packs.lock", "absent"),
        (2, ".codeproof", ""),
        (3, ".codeproof/packs/orders", ""),
        (4, ".codeproof/packs/orders/1.0.0", ""),
    ] {
        let project = format!("proj{n}");
        let outside = d.path(&format!("outside{n}"));
        std::fs::create_dir_all(outside.join("1.0.0")).unwrap();
        std::fs::write(outside.join("1.0.0/keep"), "k").unwrap();
        let lock = "{\"schema\":\"codeproof-packs-lock/1\",\"packs\":[]}";
        std::fs::write(outside.join("keep"), lock).unwrap();
        let at = d.path(&project).join(link);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let init = Command::new("git")
            .args(["init", "-q"])
            .arg(d.path(&project))
            .status();
        assert!(init.unwrap().success());
        std::os::unix::fs::symlink(outside.join(target), &at).unwrap();
        let (code, out, err) = d.run(&[
            "pack",
            "install",
            "orders",
            "--index",
            "market/index.json",
            "--trust",
            "org.pub",
            "--allow-licence",
            "MIT",
            "--root",
            &project,
        ]);
        // A link at the lock's place is replaced; one on the way is refused.
        assert_eq!(code, if n < 2 { 0 } else { 2 }, "{link}: {out}{err}");
        let mut left: Vec<_> = std::fs::read_dir(&outside)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["1.0.0", "keep"], "{link}");
        assert_eq!(std::fs::read_to_string(outside.join("keep")).unwrap(), lock);
        assert_eq!(std::fs::read_dir(outside.join("1.0.0")).unwrap().count(), 1);
    }
}

/// A mutant's result depends on every file the tests can read, whatever its
/// name: git quotes this one.
// @req(CP-72)
#[test]
fn a_changed_test_input_with_an_unusual_name_is_not_answered_from_the_cache() {
    use codeproof::verifier::{VerifyOptions, verify_project};
    let d = Dir::new();
    d.git(&["init", "-q", "-b", "main"]);
    d.write(
        "Cargo.toml",
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    d.write(
        "Cargo.lock",
        "version = 3\n\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\n",
    );
    d.write(".gitignore", "target/\n.codeproof/\n");
    d.write("src/lib.rs", "pub fn over(x: u32) -> bool {\n    x > 4\n}\n\n#[cfg(test)]\nmod tests {\n    // @req(R1)\n    #[test]\n    fn limits() {\n        assert!(super::over(5));\n        assert!(!super::over(4));\n    }\n}\n");
    d.write("codeproof.toml", "[project]\nname = \"s\"\ntest_command = \"cargo test --offline\"\n[[requirements]]\nid = \"R1\"\ntitle = \"t\"\nfiles = [\"src/lib.rs\"]\n");
    let name = "tests/data/caf\u{e9} \u{202e}.txt";
    d.write(name, "1\n").commit();
    let mut opts = VerifyOptions::for_path(d.path(""));
    opts.run_mutation = true;
    opts.max_mutants = 1;
    opts.jobs = 1;
    opts.write_artifact = true;
    let hits = || verify_project(&opts).unwrap().mutation.unwrap().cached_hits;
    assert_eq!(hits(), 0);
    assert_eq!(hits(), 1, "control: nothing changed");
    d.write(name, "2\n");
    assert_eq!(hits(), 0);
}
