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
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "accuracy",
            "--format",
            "markdown",
            "--output",
            "docs/ACCURACY.md",
            "--check",
        ],
    );
    assert_eq!(code, Some(0), "{err}");

    // A hand edit to the generated document fails the check.
    let t = tempfile::tempdir().unwrap();
    let doc = t.path().join("ACCURACY.md");
    let text = fs::read_to_string(repo().join("docs/ACCURACY.md")).unwrap();
    fs::write(&doc, text.replacen("| `CP001` |", "| `CP001` | edited", 1)).unwrap();
    let (code, _, err) = run(
        &repo(),
        &[
            "bench",
            "--suite",
            "accuracy",
            "--format",
            "markdown",
            "--output",
            doc.to_str().unwrap(),
            "--check",
        ],
    );
    assert_eq!(code, Some(1));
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
    let r = bench::run_accuracy_suite(&repo().join("fixtures/bench")).unwrap();
    for m in &r.misclassified {
        assert!(
            text.contains(&format!("`{}`", m.case_id)),
            "{} not listed",
            m.case_id
        );
    }
}
