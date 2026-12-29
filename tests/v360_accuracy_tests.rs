//! v0.36: every rule measured (CP-64).
//!
//! `bench --suite accuracy` scores the regression and dev suites plus the
//! on-disk corpus in `fixtures/bench`: file cases and small projects (so the
//! coverage and diff rules CP010, CP011 and CP014 are scored like the static
//! ones), with near-miss negatives per rule, Wilson intervals, provenance for
//! every case, and a gate on the minimum case counts. `docs/ACCURACY.md` is
//! generated from it and CI fails if it drifts.

use codeproof::bench::{self, BenchSuite, cases};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn run(dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// A one-rule corpus: a manifest plus files, in a fresh directory.
fn corpus(rule: &str, manifest: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    write(
        &t.path().join(rule).join("cases.toml"),
        &format!("rule = \"{rule}\"\n{manifest}"),
    );
    for (name, text) in files {
        write(&t.path().join(rule).join(name), text);
    }
    t
}

fn load_err(rule: &str, manifest: &str, files: &[(&str, &str)]) -> String {
    let t = corpus(rule, manifest, files);
    format!("{:#}", cases::load(t.path()).unwrap_err())
}

const TODO_RS: &str = "pub fn charge(amount: u64) -> u64 {\n    todo!()\n}\n";
const REAL_RS: &str = "pub fn charge(amount: u64) -> u64 {\n    amount * 2\n}\n";

fn file_case(id: &str, label: &str, file: &str, extra: &str) -> String {
    format!(
        "[[case]]\nid = \"{id}\"\nlabel = \"{label}\"\nlanguage = \"rust\"\nfile = \"{file}\"\npath = \"src/billing.rs\"\n{extra}\n"
    )
}

// @req(CP-64)
#[test]
fn the_case_loader_refuses_a_case_it_cannot_trust() {
    let files = [("rust/p.rs", TODO_RS)];
    let authored = "origin = \"authored\"";
    // Accepted: authored, and real with a pinned source and allowed licence.
    let ok = corpus(
        "CP001",
        &format!(
            "{}{}",
            file_case("a", "positive", "rust/p.rs", authored),
            file_case(
                "b",
                "negative",
                "rust/p.rs",
                &format!(
                    "origin = \"real\"\nsource = \"https://github.com/o/r/blob/{SHA}/src/x.rs#L1-L3\"\nlicense = \"MIT\""
                )
            )
        ),
        &files,
    );
    let loaded = cases::load(ok.path()).unwrap();
    assert_eq!(loaded.len(), 2);
    assert!(loaded[0].positive && !loaded[1].positive);
    assert_eq!(loaded[1].origin, cases::Origin::Real);
    // An SPDX `OR` choice is allowed only when every choice is allowed.
    assert!(cases::license_allowed("MIT OR Apache-2.0"));
    assert!(!cases::license_allowed("MIT OR GPL-3.0"));
    assert!(!cases::license_allowed("MIT AND Apache-2.0"));
    assert!(!cases::license_allowed(""));

    let cases_refused = [
        (
            file_case(
                "a",
                "positive",
                "rust/p.rs",
                "origin = \"real\"\nsource = \"https://github.com/o/r/blob/main/src/x.rs\"\nlicense = \"MIT\"",
            ),
            "pinned to a commit",
        ),
        (
            file_case(
                "a",
                "positive",
                "rust/p.rs",
                &format!(
                    "origin = \"real\"\nsource = \"https://github.com/o/r/blob/{SHA}/x.rs\"\nlicense = \"GPL-3.0\""
                ),
            ),
            "is not one of",
        ),
        (
            file_case(
                "a",
                "positive",
                "rust/p.rs",
                &format!(
                    "origin = \"real\"\nsource = \"https://github.com/o/r/blob/{SHA}/x.rs\"\nlicense = \"MIT AND GPL-3.0\""
                ),
            ),
            "is not one of",
        ),
        (
            file_case(
                "a",
                "positive",
                "rust/p.rs",
                &format!(
                    "origin = \"real\"\nsource = \"https://github.com/o/r/blob/{SHA}/x.rs\"\nlicense = \"MIT OR GPL-3.0\""
                ),
            ),
            "is not one of",
        ),
        (
            file_case(
                "a",
                "positive",
                "rust/p.rs",
                "origin = \"authored\"\nlicense = \"MIT\"",
            ),
            "authored case has no",
        ),
        (
            format!(
                "{}{}",
                file_case("a", "positive", "rust/p.rs", authored),
                file_case("a", "negative", "rust/p.rs", authored)
            ),
            "duplicate id",
        ),
        (
            file_case("a", "positive", "rust/p.rs", "origin = \"authored\"\nalso = [\"CP001\"]"),
            "the case's own rule",
        ),
        (
            file_case("a", "positive", "rust/missing.rs", authored),
            "Failed to read",
        ),
        (
            "[[case]]\nid = \"a\"\nlabel = \"positive\"\nlanguage = \"rust\"\nfile = \"rust/p.rs\"\norigin = \"authored\"\n".to_string(),
            "needs `path`",
        ),
        (
            "[[case]]\nid = \"a\"\nlabel = \"positive\"\nlanguage = \"cobol\"\nfile = \"rust/p.rs\"\npath = \"x\"\norigin = \"authored\"\n".to_string(),
            "unknown language",
        ),
        (
            "[[case]]\nid = \"a\"\nlabel = \"maybe\"\nlanguage = \"rust\"\nfile = \"rust/p.rs\"\npath = \"x\"\norigin = \"authored\"\n".to_string(),
            "Failed to parse",
        ),
        (
            file_case("a", "positive", "rust/p.rs", "origin = \"authored\"\nlabelled_by = \"x\""),
            "Failed to parse",
        ),
    ];
    for (manifest, want) in &cases_refused {
        let err = load_err("CP001", manifest, &files);
        assert!(err.contains(want), "want {want:?} in {err}");
    }
    // A manifest in the wrong rule's directory.
    let t = corpus("CP002", "", &[]);
    fs::write(t.path().join("CP002/cases.toml"), "rule = \"CP001\"\n").unwrap();
    let err = format!("{:#}", cases::load(t.path()).unwrap_err());
    assert!(err.contains("is in directory"), "{err}");
    // A missing corpus is an error, never an empty measurement.
    let err = format!("{:#}", cases::load(&t.path().join("nope")).unwrap_err());
    assert!(err.contains("not found"), "{err}");
}

// @req(CP-64)
#[test]
fn positives_negatives_and_unscored_rules_are_counted_per_rule_and_language() {
    let manifest = format!(
        "{}{}{}",
        file_case("pos", "positive", "rust/p.rs", "origin = \"authored\""),
        file_case("neg-ok", "negative", "rust/n.rs", "origin = \"authored\""),
        // A negative the rule fires on: a false positive, listed with its target.
        file_case("neg-fp", "negative", "rust/p.rs", "origin = \"authored\""),
    );
    let t = corpus(
        "CP001",
        &manifest,
        &[("rust/p.rs", TODO_RS), ("rust/n.rs", REAL_RS)],
    );
    let r = bench::run_accuracy_suite(t.path()).unwrap();
    let cp001 = r.per_rule.iter().find(|x| x.rule_id == "CP001").unwrap();
    // The embedded suites contribute positives too; the disk ones add one.
    let embedded = bench::run_benchmark_suite(BenchSuite::All, None).unwrap();
    let base = embedded
        .per_rule
        .iter()
        .find(|x| x.rule_id == "CP001")
        .unwrap();
    assert_eq!(cp001.expected, base.expected + 1);
    assert_eq!(cp001.tp, base.tp + 1);
    assert_eq!(cp001.negatives, 2);
    assert_eq!(cp001.tn, 1);
    assert_eq!(cp001.specificity, Some(0.5));
    assert_eq!(cp001.authored_cases, 3);
    assert_eq!(cp001.fp, base.fp + 1);
    let miss = r
        .misclassified
        .iter()
        .find(|m| m.case_id == "neg-fp")
        .expect("the false positive is listed");
    assert_eq!(miss.kind, "false_positive");
    assert_eq!(miss.negative_for.as_deref(), Some("CP001"));
    let cell = r
        .per_rule_language
        .iter()
        .find(|c| c.rule_id == "CP001" && c.language == "Rust")
        .unwrap();
    assert_eq!(cell.negatives, 2);
    assert_eq!(cell.tn, 1);

    // `also` takes a rule out of scoring on that case: here the case's
    // CP001 firing is not counted against CP002's negative.
    let manifest = file_case(
        "neg-also",
        "negative",
        "rust/p.rs",
        "origin = \"authored\"\nalso = [\"CP001\"]",
    );
    let t = corpus("CP002", &manifest, &[("rust/p.rs", TODO_RS)]);
    let r = bench::run_accuracy_suite(t.path()).unwrap();
    assert!(!r.misclassified.iter().any(|m| m.case_id == "neg-also"));
    let cp002 = r.per_rule.iter().find(|x| x.rule_id == "CP002").unwrap();
    assert_eq!((cp002.negatives, cp002.tn), (1, 1));
}

fn project(dir: &Path, coverage: &str, test_command: &str) {
    write(
        &dir.join("src/expiry.ts"),
        "export function isExpired(exp: number): boolean {\n  return exp < 100;\n}\n",
    );
    write(
        &dir.join("tests/expiry.test.ts"),
        "import { isExpired } from '../src/expiry';\n// @req(EXP-01)\ntest('expires', () => {\n  expect(isExpired(5)).toBe(true);\n});\n",
    );
    write(
        &dir.join("codeproof.toml"),
        &format!(
            "[project]\nname = \"x\"\n{test_command}\n[[requirements]]\nid = \"EXP-01\"\ntitle = \"Expiry\"\nfiles = [\"src/expiry.ts\"]\ntests = [\"EXP-01\"]\nmin_assertions = 1\n[requirements.evidence]\nruntime_required = true\n"
        ),
    );
    write(&dir.join("coverage/lcov.info"), coverage);
}

const UNEXECUTED: &str = "TN:\nSF:src/expiry.ts\nDA:1,0\nDA:2,0\nLF:2\nLH:0\nend_of_record\n";
const EXECUTED: &str = "TN:\nSF:src/expiry.ts\nDA:1,1\nDA:2,1\nLF:2\nLH:2\nend_of_record\n";

// @req(CP-64)
#[test]
fn project_cases_score_the_coverage_and_diff_rules() {
    // CP010: a mapped file with no executed line fires; executed does not.
    let t = tempfile::tempdir().unwrap();
    project(
        &t.path().join("CP010/p/head"),
        UNEXECUTED,
        "test_command = \"true\"",
    );
    project(
        &t.path().join("CP010/n/head"),
        EXECUTED,
        "test_command = \"true\"",
    );
    write(
        &t.path().join("CP010/cases.toml"),
        "rule = \"CP010\"\n[[case]]\nid = \"p\"\nlabel = \"positive\"\nlanguage = \"typescript\"\nproject = \"p\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n[[case]]\nid = \"n\"\nlabel = \"negative\"\nlanguage = \"typescript\"\nproject = \"n\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n",
    );
    // CP014: the mapped file changed against base/ while the tests failed;
    // its near miss changed the same file with passing, covering tests.
    for (name, cmd, cov) in [("p", "false", EXECUTED), ("n", "true", EXECUTED)] {
        let d = t.path().join("CP014").join(name);
        project(&d.join("base"), cov, &format!("test_command = \"{cmd}\""));
        project(&d.join("head"), cov, &format!("test_command = \"{cmd}\""));
        write(
            &d.join("head/src/expiry.ts"),
            "export function isExpired(exp: number): boolean {\n  return exp <= 100;\n}\n",
        );
    }
    write(
        &t.path().join("CP014/cases.toml"),
        "rule = \"CP014\"\n[[case]]\nid = \"dp\"\nlabel = \"positive\"\nlanguage = \"typescript\"\nproject = \"p\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n[[case]]\nid = \"dn\"\nlabel = \"negative\"\nlanguage = \"typescript\"\nproject = \"n\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n",
    );
    let r = bench::run_accuracy_suite(t.path()).unwrap();
    for rule in ["CP010", "CP014"] {
        let m = r.per_rule.iter().find(|x| x.rule_id == rule).unwrap();
        assert_eq!(
            (m.expected, m.tp, m.negatives, m.tn),
            (1, 1, 1, 1),
            "{rule}: {:?}",
            r.misclassified
        );
    }
    // Rules that read a report apply to any language: no per-language floor.
    assert!(!r.coverage_gaps.iter().any(|g| g.starts_with("CP010 ×")));
    assert!(
        r.coverage_gaps
            .iter()
            .any(|g| g == "CP010: 1 positive case(s), needs 15")
    );
}

// @req(CP-64)
#[test]
fn the_suite_fails_below_the_minimum_counts_and_names_each_gap() {
    let t = corpus(
        "CP017",
        &file_case("x", "negative", "rust/n.rs", "origin = \"authored\""),
        &[("rust/n.rs", REAL_RS)],
    );
    let dir = t.path().to_str().unwrap();
    let (code, _, err) = run(&repo(), &["bench", "--suite", "accuracy", "--corpus", dir]);
    assert_eq!(code, Some(1), "{err}");
    // The registry's languages for CP017 are TypeScript and JavaScript.
    for lang in ["TypeScript", "JavaScript"] {
        let line = err
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("CP017 × {lang}:")))
            .unwrap_or_else(|| panic!("no {lang} gap in {err}"));
        assert!(line.ends_with("needs 15"), "{line}");
    }
    assert!(!err.contains("CP017 × Rust"), "{err}");
    assert!(err.contains("CP017: 1 negative case(s), needs 15"), "{err}");
    // Other suites have no gate.
    let (code, _, _) = run(&repo(), &["bench", "--suite", "regression"]);
    assert_eq!(code, Some(0));
    // The documented floor: 15 of 15 still leaves recall's lower bound near 80%.
    let ci = bench::wilson_ci_95(15, 15);
    assert!((0.79..=0.81).contains(&ci.lower), "{ci:?}");
}

// @req(CP-64)
#[test]
fn the_committed_corpus_loads_meets_every_minimum_and_matches_accuracy_md() {
    let dir = repo().join("fixtures/bench");
    let loaded = cases::load(&dir).unwrap();
    assert!(loaded.len() >= 1000, "{} cases", loaded.len());
    for c in &loaded {
        if c.origin == cases::Origin::Real {
            let s = c.source.as_deref().unwrap();
            assert!(s.starts_with("https://github.com/"), "{}: {s}", c.id);
        }
    }
    let check = |doc: &str| {
        let format = ["bench", "--suite", "accuracy", "--format", "markdown"];
        run(
            &repo(),
            &[&format[..], &["--output", doc, "--check"]].concat(),
        )
    };
    // A hand edit to the generated document fails the check.
    let t = tempfile::tempdir().unwrap();
    let doc = t.path().join("ACCURACY.md");
    let text = fs::read_to_string(repo().join("docs/ACCURACY.md")).unwrap();
    fs::write(&doc, text.replacen("| `CP001` |", "| `CP001` | edited", 1)).unwrap();
    // Each measures the whole corpus, so the two at once.
    let (committed, edited) = std::thread::scope(|s| {
        let edited = s.spawn(|| check(doc.to_str().unwrap()));
        (check("docs/ACCURACY.md"), edited.join().unwrap())
    });
    assert_eq!(committed.0, Some(0), "{}", committed.2);
    let (code, _, err) = edited;
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("out of date"), "{err}");
    // --check never writes.
    assert!(fs::read_to_string(&doc).unwrap().contains("edited"));
}

// @req(CP-64)
#[test]
fn accuracy_md_reports_intervals_as_estimates_and_lists_every_error() {
    let text = fs::read_to_string(repo().join("docs/ACCURACY.md")).unwrap();
    for needle in [
        "estimates on this corpus",
        "not pass bars",
        "coverage floors",
        "## Per rule and language",
        "## Every error",
        "Real / authored",
    ] {
        assert!(text.contains(needle), "missing {needle:?}");
    }
    // No timing: the document is reproducible.
    assert!(!text.contains(" ms"), "timings make the document drift");
    // The cases that are a file. Those that are a project take thirty processes
    // each, and the test above measures them twice.
    let t = tempfile::tempdir().unwrap();
    let mut files_only = 0;
    for rule in fs::read_dir(repo().join("fixtures/bench")).unwrap() {
        let rule = rule.unwrap().path();
        let manifest = fs::read_to_string(rule.join("cases.toml")).unwrap();
        if !manifest.lines().any(|l| l.starts_with("project = ")) {
            copy(&rule, &t.path().join(rule.file_name().unwrap()));
            files_only += 1;
        }
    }
    assert_eq!(files_only, 14, "all rules but CP010, CP011 and CP014");
    let r = bench::run_accuracy_suite(t.path()).unwrap();
    assert!(!r.misclassified.is_empty());
    for m in &r.misclassified {
        assert!(
            text.contains(&format!("`{}`", m.case_id)),
            "{} not listed",
            m.case_id
        );
    }
    // And of all cases: as many errors are listed as are counted at the top,
    // which `--check` compares with a new run.
    let line = text.lines().find(|l| l.starts_with("Suite: ")).unwrap();
    let count = |after: &str| -> usize {
        let rest = &line[line.find(after).unwrap() + after.len()..];
        let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
        digits.unwrap().parse().unwrap()
    };
    let (_, errors) = text.split_once("## Every error").unwrap();
    let rows: Vec<Vec<&str>> = errors
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| l.split('|').map(str::trim).collect())
        .collect();
    let of = |kind: &str| rows.iter().filter(|r| r[2] == kind).count();
    assert_eq!(of("false negative"), count("FN "));
    // Each rule that fired and was not expected is one false positive.
    let extra = |r: &Vec<&str>| {
        let fired = r[5].split(", ").filter(|f| *f != "nothing");
        fired.filter(|f| *f != r[3]).count()
    };
    let extras = rows.iter().filter(|r| r[2] != "false negative").map(extra);
    assert_eq!(extras.sum::<usize>(), count("FP "));
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            fs::copy(e.path(), &to).unwrap();
        }
    }
}

// ---------------------------------------------------------------------------
// Detector fixes from triaging the first measurement. Each test pairs the
// false positive or miss the corpus exposed with a control that must keep
// its finding, so a fix that silences the rule outright fails here.
// ---------------------------------------------------------------------------

/// Kinds reported per file by `scan` on a repository holding `files`.
fn scan_kinds(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let t = tempfile::tempdir().unwrap();
    for (name, text) in files {
        write(&t.path().join(name), text);
    }
    let (_, out, err) = run(
        t.path(),
        &[
            "--color",
            "never",
            "scan",
            ".",
            "--format",
            "json",
            "--no-cache",
        ],
    );
    let v: serde_json::Value =
        serde_json::from_str(&out).unwrap_or_else(|_| panic!("scan output: {out}\n{err}"));
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["file"].as_str().unwrap().to_string(),
                f["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn has(kinds: &[(String, String)], file: &str, kind: &str) -> bool {
    kinds.iter().any(|(f, k)| f == file && k == kind)
}

// @req(CP-64)
#[test]
fn mock_names_must_end_a_word_and_conftest_is_test_support() {
    let k = scan_kinds(&[
        (
            "src/layout.js",
            "export function mockupLayout(w) { return w * 2; }\nexport function stubbornRetry(n) { return n + 1; }\n",
        ),
        (
            "src/client.js",
            "export function mockUser() { return { id: 1 }; }\n",
        ),
        (
            "src/Mockup.java",
            "class Mockup {\n  int mockupWidth() { return 3; }\n  int mockPrice() { return 0; }\n}\n",
        ),
        ("conftest.py", "def fake_clock():\n    return 0\n"),
        ("app/fakes.py", "def fake_clock():\n    return 0\n"),
    ]);
    assert!(!has(&k, "src/layout.js", "mocked_production"), "{k:?}");
    assert!(has(&k, "src/client.js", "mocked_production"), "{k:?}");
    let java: Vec<_> = k
        .iter()
        .filter(|(f, kd)| f == "src/Mockup.java" && kd == "mocked_production")
        .collect();
    assert_eq!(java.len(), 1, "only mockPrice is a mock name: {k:?}");
    assert!(!has(&k, "conftest.py", "mocked_production"), "{k:?}");
    assert!(has(&k, "app/fakes.py", "mocked_production"), "{k:?}");
}

// @req(CP-64)
#[test]
fn a_go_skip_counts_only_on_the_tests_own_handle() {
    let k = scan_kinds(&[
        (
            "lexer_test.go",
            "package lex\n\nimport \"testing\"\n\nfunc TestLexer(t *testing.T) {\n\tl := New(\"a b\")\n\tl.Skip()\n\tif l.Next() != \"b\" {\n\t\tt.Fatal(\"want b\")\n\t}\n}\n",
        ),
        (
            "skip_test.go",
            "package lex\n\nimport \"testing\"\n\nfunc TestLater(tt *testing.T) {\n\ttt.Skip(\"flaky\")\n\tif New(\"a\").Next() != \"a\" {\n\t\ttt.Fatal(\"want a\")\n\t}\n}\n",
        ),
        (
            "suite_test.go",
            "package lex\n\nfunc (s *LexSuite) TestSuite() {\n\ts.T().Skip(\"wip\")\n\ts.Equal(\"a\", New(\"a\").Next())\n}\n",
        ),
    ]);
    assert!(!has(&k, "lexer_test.go", "skipped_test"), "{k:?}");
    assert!(has(&k, "skip_test.go", "skipped_test"), "{k:?}");
}

// @req(CP-64)
#[test]
fn a_pem_header_is_a_secret_only_with_key_material_after_it() {
    // Assembled at run time: the file holds the literal, this source does not.
    let begin = |kind: &str| format!("-----BEGIN {kind}PRIVATE {}-----", "KEY");
    let end = |kind: &str| format!("-----END {kind}PRIVATE {}-----", "KEY");
    let body = "MHcCAQEEIFAKEbench0rust0ec0key0value0not0real00000000oAoGCCqGSM49";
    let marker = format!(
        "pub const BEGIN: &str = \"{}\";\npub const END: &str = \"{}\";\n",
        begin(""),
        end("")
    );
    let ec = format!(
        "pub const KEY: &str = \"{}\n{body}\n{}\";\n",
        begin("EC "),
        end("EC ")
    );
    let ssh = format!(
        "const K = `{}\n{body}\n{}`;\n",
        begin("OPENSSH "),
        end("OPENSSH ")
    );
    let k = scan_kinds(&[
        ("src/pem.rs", &marker),
        ("src/device.rs", &ec),
        ("src/deploy.js", &ssh),
    ]);
    assert!(!has(&k, "src/pem.rs", "hardcoded_secret"), "{k:?}");
    assert!(has(&k, "src/device.rs", "hardcoded_secret"), "{k:?}");
    assert!(has(&k, "src/deploy.js", "hardcoded_secret"), "{k:?}");
}

// @req(CP-64)
#[test]
fn library_assertions_count_but_an_unresolved_assert_name_does_not() {
    let k = scan_kinds(&[
        (
            "tests/snap.rs",
            "#[test]\nfn renders() {\n    let out = codeproof_demo::render(1);\n    insta::assert_snapshot!(out);\n}\n",
        ),
        (
            "tests/none.rs",
            "#[test]\nfn renders_nothing() {\n    let _out = codeproof_demo::render(1);\n}\n",
        ),
        (
            "tests/test_notify.py",
            "from unittest import mock\nfrom app import notify\n\ndef test_sends():\n    sender = mock.Mock()\n    notify(sender, 'hi')\n    sender.send.assert_called_once_with('hi')\n",
        ),
        (
            "tests/test_unresolved.py",
            "import importlib\n\ndef test_dynamic():\n    h = importlib.import_module('x')\n    h.assert_ok(1)\n",
        ),
    ]);
    assert!(!has(&k, "tests/snap.rs", "assertionless_test"), "{k:?}");
    assert!(has(&k, "tests/none.rs", "assertionless_test"), "{k:?}");
    assert!(
        !has(&k, "tests/test_notify.py", "assertionless_test"),
        "{k:?}"
    );
    assert!(
        has(&k, "tests/test_unresolved.py", "assertionless_test"),
        "{k:?}"
    );
}

// @req(CP-64)
#[test]
fn a_local_written_inside_a_callback_is_not_a_pure_constant() {
    let k = scan_kinds(&[
        (
            "src/bus.ts",
            "export function on(e: string, f: (v: number) => void) { f(1); }\n",
        ),
        (
            "tests/bus.test.ts",
            "import { on } from '../src/bus';\n\ntest('delivers', () => {\n  let got = 0;\n  on('e', (v) => { got = v; });\n  expect(got).toBe(1);\n});\n",
        ),
        (
            "tests/seen.test.ts",
            "import { ids } from '../src/ids';\n\ntest('collects', () => {\n  const seen: number[] = [];\n  ids().forEach((x) => seen.push(x));\n  expect(seen).toEqual([1]);\n});\n",
        ),
        (
            "src/client.ts",
            "export function createClient(o: { fetch: (u: string) => Promise<number> }) {\n  return { get: (p: string) => o.fetch('/v1' + p) };\n}\n",
        ),
        (
            "tests/inject.test.ts",
            "import { createClient } from '../src/client';\n\ntest('prefixes paths', async () => {\n  let captured: string | undefined;\n  const client = createClient({\n    fetch: async (u: string) => {\n      captured = u;\n      return 200;\n    },\n  });\n  await client.get('/users');\n  expect(captured).toBe('/v1/users');\n});\n",
        ),
        (
            "src/ids.ts",
            "export function ids(): number[] { return [1]; }\n",
        ),
        (
            "tests/pure.test.ts",
            "import { on } from '../src/bus';\n\ntest('pure', () => {\n  const got = 1;\n  on('e', () => {});\n  expect(got).toBe(1);\n});\n",
        ),
    ]);
    assert!(
        !has(&k, "tests/bus.test.ts", "disconnected_assertion"),
        "{k:?}"
    );
    assert!(
        !has(&k, "tests/seen.test.ts", "disconnected_assertion"),
        "{k:?}"
    );
    assert!(
        !has(&k, "tests/inject.test.ts", "disconnected_assertion"),
        "a local set by an injected callback: {k:?}"
    );
    assert!(
        has(&k, "tests/pure.test.ts", "disconnected_assertion"),
        "{k:?}"
    );
}

// @req(CP-64)
#[test]
fn a_rust_result_expect_is_not_a_js_matcher() {
    let k = scan_kinds(&[
        (
            "tests/parse.rs",
            "#[test]\nfn parses() {\n    let v = codeproof_demo::parse(\"1\").expect(\"parses\");\n    assert!(v.is_some());\n}\n",
        ),
        (
            "tests/parse_value.rs",
            "#[test]\nfn parses_value() {\n    let v = codeproof_demo::parse(\"1\").expect(\"parses\");\n    assert_eq!(v, Some(1));\n}\n",
        ),
    ]);
    assert!(has(&k, "tests/parse.rs", "weak_oracle"), "{k:?}");
    assert!(!has(&k, "tests/parse_value.rs", "weak_oracle"), "{k:?}");
}

// @req(CP-64)
#[test]
fn python_assertions_inside_loops_branches_and_try_are_seen() {
    let k = scan_kinds(&[
        (
            "tests/test_loop.py",
            "from app import save, load\n\ndef test_roundtrip():\n    save(1)\n    for _ in range(2):\n        assert load() == 1\n",
        ),
        (
            "tests/test_ignored.py",
            "from app import save, load\n\ndef test_ignored():\n    save(1)\n    assert 1 == 1\n",
        ),
    ]);
    assert!(
        !has(&k, "tests/test_loop.py", "ignored_production_return"),
        "{k:?}"
    );
    assert!(
        !has(&k, "tests/test_loop.py", "disconnected_assertion"),
        "{k:?}"
    );
    assert!(
        has(&k, "tests/test_ignored.py", "ignored_production_return"),
        "{k:?}"
    );
}

// @req(CP-64)
#[test]
fn a_call_expected_to_raise_is_not_an_ignored_return() {
    let k = scan_kinds(&[
        (
            "tests/test_timeout.py",
            "import pytest\nfrom app import fetch, Timeout\n\ndef test_times_out():\n    try:\n        fetch('slow')\n        pytest.fail('should time out')\n    except Timeout:\n        pass\n",
        ),
        (
            "tests/test_swallowed.py",
            "from app import fetch\n\ndef test_fetch_then_nothing():\n    try:\n        fetch('slow')\n    except ValueError:\n        pass\n    assert 1 == 1\n",
        ),
    ]);
    assert!(
        !has(&k, "tests/test_timeout.py", "ignored_production_return"),
        "{k:?}"
    );
    assert!(
        has(&k, "tests/test_swallowed.py", "ignored_production_return"),
        "{k:?}"
    );
}

fn git_in(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t.invalid"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
}

/// A CP010 case without a base and a CP014 pair with one.
fn hermetic_corpus(root: &Path) {
    project(
        &root.join("CP010/p/head"),
        UNEXECUTED,
        "test_command = \"true\"",
    );
    write(
        &root.join("CP010/cases.toml"),
        "rule = \"CP010\"\n[[case]]\nid = \"p\"\nlabel = \"positive\"\nlanguage = \"typescript\"\nproject = \"p\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n",
    );
    for (name, cmd) in [("p", "false"), ("n", "true")] {
        let d = root.join("CP014").join(name);
        project(
            &d.join("base"),
            EXECUTED,
            &format!("test_command = \"{cmd}\""),
        );
        project(
            &d.join("head"),
            EXECUTED,
            &format!("test_command = \"{cmd}\""),
        );
        write(
            &d.join("head/src/expiry.ts"),
            "export function isExpired(exp: number): boolean {\n  return exp <= 100;\n}\n",
        );
    }
    write(
        &root.join("CP014/cases.toml"),
        "rule = \"CP014\"\n[[case]]\nid = \"dp\"\nlabel = \"positive\"\nlanguage = \"typescript\"\nproject = \"p\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n[[case]]\nid = \"dn\"\nlabel = \"negative\"\nlanguage = \"typescript\"\nproject = \"n\"\ncoverage = \"coverage/lcov.info\"\norigin = \"authored\"\n",
    );
}

// @req(CP-64)
#[test]
fn project_cases_never_touch_the_callers_repository_config_or_ignores() {
    let t = tempfile::tempdir().unwrap();
    let corpus_dir = t.path().join("corpus");
    hermetic_corpus(&corpus_dir);
    // A repository the caller's environment points at.
    let victim = t.path().join("victim");
    write(&victim.join("a"), "keep\n");
    git_in(&victim, &["init", "-q"]);
    git_in(&victim, &["add", "-A"]);
    git_in(&victim, &["commit", "-q", "-m", "one"]);
    // A host whose global config runs a failing hook, and an enclosing
    // repository (TMPDIR inside it) that ignores every TypeScript file.
    let hook_dir = t.path().join("hooks");
    write(&hook_dir.join("pre-commit"), "#!/bin/sh\nexit 1\n");
    // Unix needs the hook executable; Windows git runs it through `sh`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            hook_dir.join("pre-commit"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let global = t.path().join("gitconfig");
    write(
        &global,
        &format!(
            "[core]\n\thooksPath = {}\n\texcludesFile = {}\n",
            // `\` is an escape in git config values: write Windows paths
            // with `/`, which git accepts.
            hook_dir.display().to_string().replace('\\', "/"),
            t.path()
                .join("global-ignore")
                .display()
                .to_string()
                .replace('\\', "/")
        ),
    );
    write(&t.path().join("global-ignore"), "*.ts\n");
    let host = t.path().join("host");
    write(&host.join(".gitignore"), "*.ts\n*.toml\n");
    git_in(&host, &["init", "-q"]);
    fs::create_dir_all(host.join("tmp")).unwrap();

    let envs: [Vec<(&str, PathBuf)>; 2] = [
        vec![("GIT_DIR", victim.join(".git"))],
        vec![
            ("GIT_INDEX_FILE", victim.join(".git/index")),
            ("GIT_CONFIG_GLOBAL", global.clone()),
            ("TMPDIR", host.join("tmp")),
        ],
    ];
    for env in &envs {
        let mut cmd = Command::new(bin());
        cmd.args([
            "bench", "--suite", "accuracy", "--format", "json", "--corpus",
        ])
        .arg(&corpus_dir)
        .current_dir(repo())
        .env("NO_COLOR", "1");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let o = cmd.output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(2), "{env:?}: {err}");
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("json report");
        for (rule, want) in [("CP010", (1, 1, 0, 0)), ("CP014", (1, 1, 1, 1))] {
            let m = v["per_rule"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["rule_id"] == rule)
                .unwrap();
            let got = (
                m["expected"].as_u64().unwrap(),
                m["tp"].as_u64().unwrap(),
                m["negatives"].as_u64().unwrap(),
                m["tn"].as_u64().unwrap(),
            );
            assert_eq!(
                got,
                (want.0, want.1, want.2, want.3),
                "{rule} under {env:?}: {err}"
            );
        }
    }
    // The victim keeps its one commit and a readable index.
    let count = git_in(&victim, &["rev-list", "--count", "HEAD"]);
    assert_eq!(String::from_utf8_lossy(&count.stdout).trim(), "1");
    assert!(git_in(&victim, &["status", "--porcelain"]).status.success());
}

// @req(CP-64)
#[test]
fn the_loader_reads_only_the_corpus_and_ids_are_plain() {
    let files = [("rust/p.rs", TODO_RS)];
    let outside = tempfile::NamedTempFile::new().unwrap();
    let refused = [
        file_case("a", "positive", "../outside.rs", "origin = \"authored\""),
        file_case(
            "a",
            "positive",
            // A TOML basic string: a Windows path's `\` must be escaped.
            &outside.path().to_str().unwrap().replace('\\', "\\\\"),
            "origin = \"authored\"",
        ),
    ];
    for manifest in &refused {
        let err = load_err("CP001", manifest, &files);
        assert!(err.contains("relative path inside"), "{err}");
    }
    let err = load_err(
        "CP001",
        &file_case("t|1", "positive", "rust/p.rs", "origin = \"authored\""),
        &files,
    );
    assert!(err.contains("letters, digits"), "{err}");
    // A commit hash in the fragment or query does not pin the excerpt.
    for src in [
        format!("https://github.com/o/r/blob/main/a.py#{SHA}"),
        format!("https://github.com/o/r/blob/main/a.py?ref={SHA}"),
        format!("https://github.com/o/r/blob/main/a.py#x/{SHA}"),
        format!("https://github.com/o/r/blob/main/a.py?ref=/{SHA}"),
    ] {
        let err = load_err(
            "CP001",
            &file_case(
                "a",
                "positive",
                "rust/p.rs",
                &format!("origin = \"real\"\nsource = \"{src}\"\nlicense = \"MIT\""),
            ),
            &files,
        );
        assert!(err.contains("pinned to a commit"), "{src}: {err}");
    }
    // Unix only: a symbolic link needs the create-symlink privilege on Windows.
    #[cfg(unix)]
    {
        let t = corpus(
            "CP001",
            &file_case("a", "positive", "rust/link.rs", "origin = \"authored\""),
            &files,
        );
        std::os::unix::fs::symlink(outside.path(), t.path().join("CP001/rust/link.rs")).unwrap();
        let err = format!("{:#}", cases::load(t.path()).unwrap_err());
        assert!(err.contains("symbolic link"), "{err}");
    }
}

// @req(CP-64)
#[test]
fn check_is_only_for_the_accuracy_markdown_and_reports_a_missing_file() {
    let t = tempfile::tempdir().unwrap();
    let out = t.path().join("out.json");
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "regression",
            "--format",
            "json",
            "--output",
            out.to_str().unwrap(),
            "--check",
        ],
    );
    assert_eq!(code, Some(2), "{err}");
    assert!(
        err.contains("--suite accuracy, or heldout over a corpus directory, and --format markdown"),
        "{err}"
    );
    let c = corpus(
        "CP017",
        &file_case("x", "negative", "rust/n.rs", "origin = \"authored\""),
        &[("rust/n.rs", REAL_RS)],
    );
    let missing = t.path().join("missing.md");
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "accuracy",
            "--corpus",
            c.path().to_str().unwrap(),
            "--format",
            "markdown",
            "--output",
            missing.to_str().unwrap(),
            "--check",
        ],
    );
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("cannot read"), "{err}");
    assert!(!missing.exists());
}

// @req(CP-64)
#[test]
fn review_fixes_keep_what_0_35_detected() {
    let begin = |kind: &str| format!("-----BEGIN {kind}PRIVATE {}-----", "KEY");
    let end = |kind: &str| format!("-----END {kind}PRIVATE {}-----", "KEY");
    let body = "MIIEpAIBAAKCAQEAbench0legacy0rsa0value0not0real0000000000000000";
    // Legacy encrypted RSA: headers and a blank line before the body.
    let legacy = format!(
        "KEY = \"\"\"{}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00112233445566778899AABBCCDDEEFF\n\n{body}\n{}\"\"\"\n",
        begin("RSA "),
        end("RSA ")
    );
    // Built from string pieces.
    let split = format!(
        "const KEY = \"{}\" +\n  \"\\n\" +\n  \"{body}\" +\n  \"{}\";\n",
        begin(""),
        end("")
    );
    // A header constant followed by unrelated code is still not a key.
    let marker = format!(
        "const BEGIN = \"{}\";\nconst averyveryverylongidentifiernamethatislongerthanthirtytwo = 1;\n",
        begin("")
    );
    let k = scan_kinds(&[
        ("src/legacy.py", &legacy),
        ("src/split.js", &split),
        ("src/marker.js", &marker),
        (
            "src/svc.js",
            "export function mockedPayment() { return 1; }\nexport function fakesRepo() { return 2; }\nexport function mockeryHelp() { return 3; }\n",
        ),
        (
            "tests/await.test.ts",
            "import { load } from '../src/load';\n\ntest('strong awaited', async () => {\n  const v = await load();\n  expect(v).toBeDefined();\n  await expect(v).toEqual({ a: 1 });\n});\n",
        ),
        (
            "tests/weak.test.ts",
            "import { load } from '../src/load';\n\ntest('weak awaited', async () => {\n  const v = await load();\n  await expect(v).toBeDefined();\n});\n",
        ),
        (
            "src/load.ts",
            "export async function load() { return { a: 1 }; }\n",
        ),
        (
            "tests/read.test.ts",
            "import { load } from '../src/load';\n\ntest('read inside callback', async () => {\n  const want = [1, 2];\n  await new Promise<void>((r) => setTimeout(() => { want.join(','); r(); }, 0));\n  expect(want).toEqual([1, 2]);\n});\n",
        ),
        (
            "pkg/sub_test.go",
            "package pkg\n\nimport \"testing\"\n\nfunc TestSub(t *testing.T) {\n\tt.Run(\"case\", func(st *testing.T) {\n\t\tst.Skip(\"flaky\")\n\t\tif Add(1, 1) != 2 {\n\t\t\tst.Fatal(\"math\")\n\t\t}\n\t})\n}\n",
        ),
        (
            "pkg/alias_test.go",
            "package pkg\n\nimport \"testing\"\n\nfunc TestAlias(t *testing.T) {\n\ttb := testing.TB(t)\n\ttb.Skip(\"later\")\n\tif Add(1, 1) != 2 {\n\t\tt.Fatal(\"math\")\n\t}\n}\n",
        ),
        (
            "pkg/add.go",
            "package pkg\n\nfunc Add(a, b int) int { return a + b }\n",
        ),
        (
            "tests/test_awaits.py",
            "from unittest import mock\nfrom app import notify\n\nasync def test_sends():\n    sender = mock.AsyncMock()\n    await notify(sender, 'hi')\n    sender.send.assert_awaited_once()\n",
        ),
    ]);
    assert!(has(&k, "src/legacy.py", "hardcoded_secret"), "{k:?}");
    assert!(has(&k, "src/split.js", "hardcoded_secret"), "{k:?}");
    assert!(!has(&k, "src/marker.js", "hardcoded_secret"), "{k:?}");
    let mocks: Vec<_> = k
        .iter()
        .filter(|(f, kd)| f == "src/svc.js" && kd == "mocked_production")
        .collect();
    assert_eq!(
        mocks.len(),
        2,
        "mockedPayment and fakesRepo, not mockeryHelp: {k:?}"
    );
    assert!(!has(&k, "tests/await.test.ts", "weak_oracle"), "{k:?}");
    assert!(has(&k, "tests/weak.test.ts", "weak_oracle"), "{k:?}");
    assert!(
        has(&k, "tests/read.test.ts", "disconnected_assertion"),
        "a read-only call in a callback writes nothing: {k:?}"
    );
    assert!(has(&k, "pkg/sub_test.go", "skipped_test"), "{k:?}");
    assert!(has(&k, "pkg/alias_test.go", "skipped_test"), "{k:?}");
    assert!(
        !has(&k, "tests/test_awaits.py", "assertionless_test"),
        "{k:?}"
    );
}
