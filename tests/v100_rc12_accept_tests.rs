//! 1.0.0-rc.12: what was not seen is said, and does not count (CP-79, the
//! acceptance part of the 1.0.0-rc.11 audit): a mapped test that is skipped,
//! a remediation that no strict gate judged, a probe that reads what another
//! one wrote, and results in a form that nobody reads. Every refusal is
//! checked beside a control.

#![cfg(unix)]

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceIntegrity, EvidenceKind, Integrity, Subject,
    SubjectKind, from_verification_report,
};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, decide};
use codeproof::accept::policy::{LoadedPolicy, Policy};
use codeproof::model::{EvidenceLevel, EvidenceStatus, FindingKind, VerificationReport};
use codeproof::verifier::{VerifyOptions, verify_project};
use std::path::{Path, PathBuf};

fn write(dir: &Path, rel: &str, text: &str) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn policy(dir: &Path, rules: &str) -> LoadedPolicy {
    let text = format!("[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"{rules}\"\n");
    Policy::load(&write(dir, "policy.toml", &text)).unwrap()
}

/// A gate that asks for nothing but what the evidence says. All else that a
/// strict one needs is there.
fn gate(policy: &LoadedPolicy, report: &AcceptanceReport, strict: bool) -> Decision {
    gate_all(policy, std::slice::from_ref(report), strict)
}

fn gate_all(policy: &LoadedPolicy, reports: &[AcceptanceReport], strict: bool) -> Decision {
    let signed = |i: usize| EvidenceIntegrity {
        path: format!("report{i}.json"),
        digest: "sha256:0".into(),
        integrity: Integrity::Signed,
        key_id: Some("k".into()),
        key_verified: Some(true),
        uncommitted: false,
        note: None,
    };
    let opts = GateOptions {
        expected_policy_digest: Some(policy.digest.clone()),
        changed_paths: Some(vec!["src/pay.x".into()]),
        changed_paths_from: Some("diff:main".into()),
        evidence: (0..reports.len()).map(signed).collect(),
        unbound: vec![None; reports.len()],
        strict,
        ..Default::default()
    };
    decide(policy, reports, &opts).unwrap()
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    let ids = || r.checks.iter().map(|c| &c.id).collect::<Vec<_>>();
    let found = r.checks.iter().find(|c| c.id == id);
    found.unwrap_or_else(|| panic!("no check {id}: {:?}", ids()))
}

// --- T1: a mapped test that is skipped -----------------------------------

struct Project {
    name: &'static str,
    /// Path and text. `~` stands for the comment that suppresses.
    files: &'static [(&'static str, &'static str)],
    /// What the runner printed, or its JUnit XML.
    output: &'static str,
    /// `max_skipped_tests`.
    budget: usize,
    /// What `limitations` name; empty for a control, which is `tested`.
    skipped: &'static str,
}

fn verify(p: &Project, budget: usize) -> VerificationReport {
    verify_with(p, budget, "")
}

/// `more` goes on with the requirement.
fn verify_with(p: &Project, budget: usize, more: &str) -> VerificationReport {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in p.files {
        let comment = format!(
            "codeproof:ignore[{}] waits for #12",
            match p.name {
                n if n.contains("only") => "focused_test",
                _ => "skipped_test",
            }
        );
        write(dir.path(), path, &text.replace('~', &comment));
    }
    let is_xml = p.output.starts_with('<');
    write(dir.path(), "printed", p.output);
    let (run, results) = match is_xml {
        true => ("cp printed junit.xml", "results = [\"junit.xml\"]\n"),
        false => ("cat printed", ""),
    };
    let config = format!(
        "[project]\nname = \"p\"\ntest_command = \"{run}\"\n{results}[thresholds]\nmax_skipped_tests = {budget}\n[[requirements]]\nid = \"R1\"\ntitle = \"refunds\"\ntests = [\"R1\"]\n{more}"
    );
    write(dir.path(), "codeproof.toml", &config);
    let mut o = VerifyOptions::for_path(dir.path().to_path_buf());
    o.use_cache = false;
    o.write_artifact = false;
    verify_project(&o).unwrap()
}

const PAY_JS: (&str, &str) = ("pay.js", "exports.refund = (p, a) => p - a;\n");
const REST_JS: &str = "const { describe, it, test, suite } = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('./pay');\n// @req(R1)\nit('gives the rest', () => { assert.equal(refund(10, 4), 6); });\n";
macro_rules! js {
    ($rest:literal) => {
        concat!(
            "const { describe, it, test, suite, describe: group } = require('node:test');\n",
            "const assert = require('node:assert');\n",
            "const { refund } = require('./pay');\n",
            "// @req(R1)\n",
            "it('gives the rest', () => { assert.equal(refund(10, 4), 6); });\n",
            $rest
        )
    };
}
/// `node --test --test-reporter=tap`: a test in a suite that is `todo` fails,
/// and the run exits with 0.
const TODO_TAP: &str = "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n  ---\n  duration_ms: 0.99\n  type: 'test'\n  ...\n# Subtest: limits\n    # Subtest: never exceeds\n    not ok 1 - never exceeds # TODO\n      ---\n      duration_ms: 4.99\n      type: 'test'\n      ...\n    1..1\nok 2 - limits # TODO\n  ---\n  duration_ms: 5.31\n  type: 'suite'\n  ...\n1..2\n# tests 2\n# suites 1\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 1\n# duration_ms 164.0\n";
const NESTED_TAP: &str = "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n  ---\n  duration_ms: 0.99\n  type: 'test'\n  ...\n# Subtest: limits\n    # Subtest: inner\n        # Subtest: never exceeds\n        not ok 1 - never exceeds # TODO\n          ---\n          duration_ms: 4.99\n          type: 'test'\n          ...\n        1..1\n    ok 1 - inner # TODO\n      ---\n      duration_ms: 5.13\n      type: 'suite'\n      ...\n    1..1\nok 2 - limits # TODO\n  ---\n  duration_ms: 5.31\n  type: 'suite'\n  ...\n1..2\n# tests 2\n# suites 2\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 1\n# duration_ms 164.0\n";
const SKIP_TAP: &str = "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n  ---\n  duration_ms: 0.99\n  type: 'test'\n  ...\n# Subtest: limits\nok 2 - limits # SKIP\n  ---\n  duration_ms: 0.1\n  type: 'suite'\n  ...\n1..2\n# tests 1\n# suites 1\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 104.0\n";
const REST_TAP: &str = "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n  ---\n  duration_ms: 0.99\n  type: 'test'\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 104.0\n";

/// The suites that say `todo` themselves.
const TODO_SUITES: &[Project] = &[
    Project {
        name: "describe.todo",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// ~\ndescribe.todo('limits', () => {\n  // @req(R1)\n  it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n});\n"
                ),
            ),
        ],
        output: TODO_TAP,
        budget: 1,
        skipped: "never exceeds (pay.test.js:9)",
    },
    Project {
        name: "suite.todo, the tag on the suite",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// @req(R1)\n// ~\nsuite.todo('limits', () => {\n  it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n});\n"
                ),
            ),
        ],
        output: TODO_TAP,
        budget: 1,
        skipped: "never exceeds (pay.test.js:9)",
    },
    Project {
        name: "a suite in one, under another name",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// ~\ngroup.todo('limits', () => {\n  describe('inner', () => {\n    // @req(R1)\n    it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n  });\n});\n"
                ),
            ),
        ],
        output: NESTED_TAP,
        budget: 1,
        skipped: "never exceeds (pay.test.js:10)",
    },
];

const CARGO: &str = "running 2 tests\ntest tests::rest ... ok\ntest tests::never_exceeds ... ignored\n\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
const CARGO_ALL: &str = "running 2 tests\ntest tests::rest ... ok\ntest tests::never_exceeds ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
const RUST: &[(&str, &str)] = &[
    (
        "Cargo.toml",
        "[package]\nname = \"pay\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    ),
    (
        "src/lib.rs",
        "pub fn refund(p: i64, a: i64) -> i64 {\n    p - a\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    // @req(R1)\n    #[test]\n    fn rest() {\n        assert_eq!(refund(10, 4), 6);\n    }\n    // @req(R1)\n    #[test]\n    #[ignore]\n    // ~\n    fn never_exceeds() {\n        assert!(refund(10, 11) >= 0);\n    }\n}\n",
    ),
];
const PAY_PY: (&str, &str) = ("pay.py", "def refund(p, a):\n    return p - a\n");
const JUNIT: &str = "<?xml version=\"1.0\"?>\n<testsuite name=\"pay\" tests=\"2\" failures=\"0\" errors=\"0\" skipped=\"1\"><testcase classname=\"shop.PayTest\" name=\"rest\" time=\"0.1\"/><testcase classname=\"shop.PayTest\" name=\"neverExceeds\" time=\"0\"><skipped/></testcase></testsuite>\n";

/// Whatever leaves the test out, and whoever has agreed to that.
const SKIPPED: &[Project] = &[
    Project {
        name: "a skipped suite within the budget",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "describe.skip('limits', () => {\n  // @req(R1)\n  it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n});\n"
                ),
            ),
        ],
        output: SKIP_TAP,
        budget: 1,
        skipped: "never exceeds (pay.test.js:8)",
    },
    Project {
        name: "Rust",
        files: RUST,
        output: CARGO,
        budget: 0,
        skipped: "never_exceeds (src/lib.rs:16)",
    },
    Project {
        name: "Python, and the results name no test",
        files: &[
            PAY_PY,
            (
                "test_pay.py",
                "import pytest\nfrom pay import refund\n\n# @req(R1)\ndef test_rest():\n    assert refund(10, 4) == 6\n\n# @req(R1)\n@pytest.mark.skip(reason=\"later\")\n# ~\ndef test_never_exceeds():\n    assert refund(10, 11) >= 0\n",
            ),
        ],
        output: ".s                                                    [100%]\n1 passed, 1 skipped in 0.01s\n",
        budget: 0,
        skipped: "test_never_exceeds (test_pay.py:11)",
    },
    Project {
        name: "Go",
        files: &[
            ("go.mod", "module pay\n\ngo 1.22\n"),
            (
                "pay.go",
                "package pay\n\nfunc Refund(p, a int) int { return p - a }\n",
            ),
            (
                "pay_test.go",
                "package pay\n\nimport \"testing\"\n\n// @req(R1)\nfunc TestRest(t *testing.T) {\n\tif Refund(10, 4) != 6 {\n\t\tt.Fatal(\"rest\")\n\t}\n}\n\n// @req(R1)\n// ~\nfunc TestNeverExceeds(t *testing.T) {\n\tt.Skip(\"later\")\n\tif Refund(10, 11) < 0 {\n\t\tt.Fatal(\"more\")\n\t}\n}\n",
            ),
        ],
        output: "=== RUN   TestRest\n--- PASS: TestRest (0.00s)\n=== RUN   TestNeverExceeds\n    pay_test.go:15: later\n--- SKIP: TestNeverExceeds (0.00s)\nPASS\nok  \tpay\t0.002s\n",
        budget: 0,
        skipped: "TestNeverExceeds (pay_test.go:14)",
    },
    Project {
        name: "Java",
        files: &[
            (
                "src/main/java/shop/Pay.java",
                "package shop;\npublic class Pay { public static int refund(int p, int a) { return p - a; } }\n",
            ),
            (
                "src/test/java/shop/PayTest.java",
                "package shop;\nimport org.junit.jupiter.api.*;\nimport static org.junit.jupiter.api.Assertions.*;\nclass PayTest {\n  // @req(R1)\n  @Test void rest() { assertEquals(6, Pay.refund(10, 4)); }\n  // @req(R1)\n  // ~\n  @Disabled(\"later\") @Test void neverExceeds() { assertTrue(Pay.refund(10, 11) >= 0); }\n}\n",
            ),
        ],
        output: JUNIT,
        budget: 0,
        skipped: "neverExceeds (src/test/java/shop/PayTest.java:9)",
    },
    Project {
        name: ".only on a test of another file",
        files: &[
            PAY_JS,
            ("a.test.js", REST_JS),
            (
                "b.test.js",
                "const { it } = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('./pay');\n// ~\nit.only('of nothing', () => { assert.equal(refund(1, 1), 0); });\n// @req(R1)\nit('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n",
            ),
        ],
        output: REST_TAP,
        budget: 0,
        skipped: "never exceeds (b.test.js:7)",
    },
];

/// What the results show to have run counts as before, and so does a skip
/// that is about no test of the requirement.
const CONTROLS: &[Project] = &[
    Project {
        name: "cargo test -- --include-ignored",
        files: RUST,
        output: CARGO_ALL,
        budget: 0,
        skipped: "",
    },
    Project {
        name: "a condition that did not hold",
        files: &[
            PAY_PY,
            (
                "test_pay.py",
                "import sys, pytest\nfrom pay import refund\n\n# @req(R1)\ndef test_rest():\n    assert refund(10, 4) == 6\n\n# @req(R1)\n@pytest.mark.skipif(sys.platform == \"win32\", reason=\"no\")\ndef test_all():\n    assert refund(10, 10) == 0\n",
            ),
        ],
        output: "test_pay.py::test_rest PASSED                                    [ 50%]\ntest_pay.py::test_all PASSED                                     [100%]\n============================== 2 passed in 0.01s ===============================\n",
        budget: 0,
        skipped: "",
    },
    Project {
        name: "a skipped test of no requirement",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// ~\ndescribe.todo('limits', () => {\n  it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n});\n"
                ),
            ),
        ],
        output: TODO_TAP,
        budget: 0,
        skipped: "",
    },
    Project {
        name: "a todo suite whose test passed",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// ~\ndescribe.todo('limits', () => {\n  // @req(R1)\n  it('never exceeds', () => { assert.equal(refund(10, 10), 0); });\n});\n"
                ),
            ),
        ],
        output: "TAP version 13\n# Subtest: limits\n    # Subtest: never exceeds\n    ok 1 - never exceeds\n    1..1\nok 1 - limits\n# Subtest: gives the rest\nok 2 - gives the rest\n1..2\n# tests 2\n# suites 1\n# pass 2\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 164.0\n",
        budget: 0,
        skipped: "",
    },
];

// A test that the source skips was left out before its requirement was
// judged, and the finding about it was to do the rest. Where there is none
// (`describe.todo`), or it is on the suite, suppressed or within the budget,
// "every mapped test was seen to pass" was said of the others.
// @req(CP-79)
#[test]
fn a_mapped_test_that_is_skipped_keeps_the_level_at_traced() {
    let dir = tempfile::tempdir().unwrap();
    let policy = policy(dir.path(), "{software.verification,requirement.*}");
    for p in TODO_SUITES.iter().chain(SKIPPED).chain(CONTROLS) {
        let r = verify(p, p.budget);
        let of = &r.requirements[0];
        let told = of.limitations.join("\n");
        assert_eq!(of.status, EvidenceStatus::Verified, "{}: {of:#?}", p.name);
        let evidence = from_verification_report(&r);
        // The default gate goes on to accept, and a strict one does not.
        let (default, strict) = (
            gate(&policy, &evidence, false),
            gate(&policy, &evidence, true),
        );
        assert_eq!(default.outcome, Outcome::Accept, "{}", p.name);
        if p.skipped.is_empty() {
            assert_eq!(
                of.evidence_level,
                EvidenceLevel::Tested,
                "{}: {told}",
                p.name
            );
            assert!(!told.contains("are skipped in the source"), "{told}");
            assert_eq!(
                strict.outcome,
                Outcome::Accept,
                "{}: {:?}",
                p.name,
                strict.reasons
            );
            continue;
        }
        assert_eq!(
            of.evidence_level,
            EvidenceLevel::Traced,
            "{}: {told}",
            p.name
        );
        assert!(told.contains(p.skipped), "{}: {told}", p.name);
        assert_eq!(strict.outcome, Outcome::Escalate, "{}", p.name);
        let warned = default.warnings.join("\n");
        assert!(warned.contains(p.skipped), "{}: {warned}", p.name);
    }
}

// `it.todo` was reported and `describe.todo` was not, although nothing in it
// can fail.
// @req(CP-79)
#[test]
fn a_suite_that_is_a_placeholder_is_reported_like_a_test() {
    let skips = |files: &[(&str, &str)]| -> Vec<usize> {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            write(dir.path(), path, text);
        }
        let r = codeproof::verifier::scan_only(dir.path(), None).unwrap();
        let skips = r
            .findings
            .iter()
            .filter(|f| f.kind == FindingKind::SkippedTest);
        skips.map(|f| f.line).collect()
    };
    for p in TODO_SUITES {
        let text = p.files[1].1;
        let at = text.lines().position(|l| l.contains('~')).unwrap() + 2;
        assert_eq!(skips(&[("pay.test.js", text)]), [at], "{}", p.name);
    }
    for (line, reported) in [
        // Vitest needs no function.
        ("describe.todo('limits');", true),
        ("describe.concurrent.todo('limits', () => {});", true),
        ("list.todo('limits');", false),
        (
            "describe('todo', () => { it('x', () => { assert.equal(refund(1, 1), 0); }); });",
            false,
        ),
    ] {
        let found = skips(&[("pay.test.js", &format!("{REST_JS}{line}\n"))]);
        assert_eq!(!found.is_empty(), reported, "{line}: {found:?}");
    }
    // Without a budget or a word about it, such a suite fails the run, as a
    // test of the kind does.
    let dir = tempfile::tempdir().unwrap();
    let mut bare = TODO_SUITES[0].files[1].1.to_string();
    bare = bare.replace("// ~\n", "");
    write(dir.path(), "pay.test.js", &bare);
    write(dir.path(), "printed", TODO_TAP);
    write(
        dir.path(),
        "codeproof.toml",
        "[project]\nname = \"p\"\ntest_command = \"cat printed\"\n[[requirements]]\nid = \"R1\"\ntitle = \"t\"\ntests = [\"R1\"]\n",
    );
    let mut o = VerifyOptions::for_path(dir.path().to_path_buf());
    o.write_artifact = false;
    let r = verify_project(&o).unwrap();
    assert_ne!(r.verdict, codeproof::model::Verdict::Pass, "{r:#?}");
}

// Where something already keeps the requirement from being verified, that is
// what is said, and nothing else about the skip.
// @req(CP-79)
#[test]
fn a_skip_that_already_counts_is_not_judged_twice() {
    // The finding is on the test, within the budget: weak, as before.
    let bare: Vec<(&str, String)> = (RUST.iter())
        .map(|(p, t)| (*p, t.replace("    // ~\n", "")))
        .collect();
    let files: Vec<(&str, &str)> = bare.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let of = |files: &[(&'static str, &'static str)], output: &'static str| {
        let files = Vec::leak(files.to_vec());
        let p = Project {
            name: "",
            files,
            output,
            budget: 9,
            skipped: "",
        };
        verify(&p, 9).requirements.remove(0)
    };
    let files: Vec<(&'static str, &'static str)> = files
        .iter()
        .map(|(p, t)| (&*p.to_string().leak(), &*t.to_string().leak()))
        .collect();
    assert_eq!(of(&files, CARGO).status, EvidenceStatus::Weak);
    // All of them: there is nothing else to go by.
    let alone = [(
        "test_pay.py",
        "import pytest\nfrom pay import refund\n\n# @req(R1)\n@pytest.mark.skip\ndef test_rest():\n    assert refund(10, 4) == 6\n",
    )];
    let r = of(
        &alone,
        "test_pay.py::test_rest SKIPPED\n1 skipped in 0.01s\n",
    );
    assert_eq!(r.status, EvidenceStatus::Failed, "{r:#?}");
    // Skipped under a condition, which the source does not decide: the run
    // says so, and the requirement is not tested.
    let condition = [(
        "test_pay.py",
        "import sys, pytest\nfrom pay import refund\n\n# @req(R1)\ndef test_rest():\n    assert refund(10, 4) == 6\n\n# @req(R1)\n@pytest.mark.skipif(sys.platform == \"linux\", reason=\"no\")\ndef test_all():\n    assert refund(10, 10) == 0\n",
    )];
    let r = of(
        &condition,
        "test_pay.py::test_rest PASSED\ntest_pay.py::test_all SKIPPED (no)\n===== 1 passed, 1 skipped in 0.01s =====\n",
    );
    assert_eq!(r.status, EvidenceStatus::NotTested, "{r:#?}");
    // `{ todo: … }` of `node:test` is no skip in the source: the run says it.
    let option = [
        PAY_JS,
        (
            "pay.test.js",
            js!(
                "describe('limits', { todo: 'not yet' }, () => {\n  // @req(R1)\n  it('never exceeds', () => { assert.throws(() => refund(10, 11)); });\n});\n"
            ),
        ),
    ];
    let r = of(&option, TODO_TAP);
    assert_eq!(r.status, EvidenceStatus::NotTested, "{r:#?}");
}

const LIMITS_OK: &str = "TAP version 13\nok 1 - gives the rest\nok 2 - limits\n1..2\n# tests 2\n# suites 0\n# pass 2\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 104.0\n";
const LIMITS_SKIP: &str = "TAP version 13\nok 1 - gives the rest\nok 2 - limits # SKIP\n1..2\n# tests 2\n# suites 0\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 1\n# todo 0\n# duration_ms 104.0\n";
const LIMITS_TODO: &str = "TAP version 13\nok 1 - gives the rest\nok 2 - limits # TODO\n1..2\n# tests 1\n# suites 1\n# pass 1\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 104.0\n";
const IT_IF: (&str, &str) = (
    "it-if.js",
    "const { it } = require('node:test');\nexports.itIf = (c) => (c ? it : it.skip);\nexports.later = it.skip;\n",
);
/// The same of a test that is no mapped test: it is not written yet, or the
/// file declares it in a way of its own.
const NOT_SEEN: &[Project] = &[
    Project {
        name: "describe.todo without a function",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!("// @req(R1)\n// ~\ndescribe.todo('limits');\n"),
            ),
        ],
        output: LIMITS_TODO,
        budget: 0,
        skipped: "limits (pay.test.js:8)",
    },
    Project {
        name: "another name for it.skip",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "const later = it.skip;\n// @req(R1)\n// ~\nlater('limits', () => { assert.throws(() => refund(10, 11)); });\n"
                ),
            ),
        ],
        output: LIMITS_SKIP,
        budget: 0,
        skipped: "limits (pay.test.js:9)",
    },
    Project {
        name: "it['skip']",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// @req(R1)\n// ~\nit['skip']('limits', () => { assert.throws(() => refund(10, 11)); });\n"
                ),
            ),
        ],
        output: LIMITS_SKIP,
        budget: 0,
        skipped: "limits (pay.test.js:8)",
    },
    Project {
        name: "a function of another file",
        files: &[
            PAY_JS,
            IT_IF,
            (
                "pay.test.js",
                js!(
                    "const { itIf } = require('./it-if');\n// @req(R1)\nitIf(false)('limits', () => { assert.throws(() => refund(10, 11)); });\n"
                ),
            ),
        ],
        output: LIMITS_SKIP,
        budget: 0,
        skipped: "no result shows it passing: pay.test.js:7.",
    },
    Project {
        name: "the same, and the tag in the test",
        files: &[
            PAY_JS,
            IT_IF,
            (
                "pay.test.js",
                js!(
                    "const { itIf } = require('./it-if');\nitIf(false)('limits', () => {\n  // @req(R1)\n  assert.throws(() => refund(10, 11));\n});\n"
                ),
            ),
        ],
        output: LIMITS_SKIP,
        budget: 0,
        skipped: "no result shows it passing: pay.test.js:8.",
    },
    Project {
        name: "a test that is commented out",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "\n// @req(R1)\n// it('limits', () => {\n//   assert.throws(() => refund(10, 11));\n// });\n"
                ),
            ),
        ],
        output: REST_TAP,
        budget: 0,
        skipped: "no result shows it passing: pay.test.js:7.",
    },
    Project {
        name: "Rust, commented out",
        files: &[
            RUST[0],
            (
                "src/lib.rs",
                "pub fn refund(p: i64, a: i64) -> i64 {\n    p - a\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    // @req(R1)\n    #[test]\n    fn rest() {\n        assert_eq!(refund(10, 4), 6);\n    }\n    // @req(R1)\n    // #[test]\n    // fn never_exceeds() {\n    //     assert!(refund(10, 11) >= 0);\n    // }\n}\n",
            ),
        ],
        output: "running 1 test\ntest tests::rest ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
        budget: 0,
        skipped: "no result shows it passing: src/lib.rs:12.",
    },
];

/// What a result shows, what is no test, and what a comment says of a file or
/// a suite whose tests have the requirement. A hook and a helper are told.
const SEEN: &[Project] = &[
    Project {
        name: "a function of another file, and it ran",
        files: &[
            PAY_JS,
            IT_IF,
            (
                "pay.test.js",
                js!(
                    "const { itIf } = require('./it-if');\n// @req(R1)\nitIf(true)('limits', () => { assert.equal(refund(1, 1), 0); });\n"
                ),
            ),
        ],
        output: LIMITS_OK,
        budget: 0,
        skipped: "",
    },
    Project {
        name: "a condition that held, and another name for it",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "const mk = process.env.PATH ? it : it.skip;\n// @req(R1)\nmk('limits', () => { assert.equal(refund(1, 1), 0); });\n"
                ),
            ),
        ],
        output: LIMITS_OK,
        budget: 0,
        skipped: "",
    },
    Project {
        name: "a header and the comment of a suite",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                "/**\n * Refunds, see @req(R1) and docs/pay.md.\n */\nconst { describe, it } = require('node:test');\nconst assert = require('node:assert');\nconst { refund } = require('./pay');\n\n// @req(R1): what is given back.\ndescribe('refund', () => {\n  // The helper of @req(R1).\n  const rest = (a) => refund(10, a);\n  // @req(R1)\n  it('gives the rest', () => { assert.equal(rest(4), 6); });\n});\n",
            ),
        ],
        output: REST_TAP,
        budget: 0,
        skipped: "bind to no test: pay.test.js:10.",
    },
    Project {
        name: "a stand-in and a hook",
        files: &[
            PAY_JS,
            (
                "pay.test.js",
                js!(
                    "// @req(R1)\njest.mock('./db', () => ({}));\n// @req(R1)\nbeforeAll('fills', () => {});\n"
                ),
            ),
        ],
        output: REST_TAP,
        budget: 0,
        skipped: "bind to no test: pay.test.js:6, pay.test.js:8.",
    },
];

// `describe.todo("x")` was no test at all, and a tag that bound to none was
// silent as soon as another test of the file had its requirement.
// @req(CP-79)
#[test]
fn a_test_that_is_not_seen_is_not_made_up_for_by_another() {
    let dir = tempfile::tempdir().unwrap();
    let policy = policy(dir.path(), "{software.verification,requirement.*}");
    for (p, level) in NOT_SEEN
        .iter()
        .map(|p| (p, EvidenceLevel::Traced))
        .chain(SEEN.iter().map(|p| (p, EvidenceLevel::Tested)))
    {
        let r = verify(p, p.budget);
        let of = &r.requirements[0];
        let told = of.limitations.join("\n");
        assert_eq!(of.status, EvidenceStatus::Verified, "{}: {of:#?}", p.name);
        assert_eq!(of.evidence_level, level, "{}: {told}", p.name);
        assert!(told.contains(p.skipped), "{}: {told}", p.name);
        let strict = gate(&policy, &from_verification_report(&r), true);
        let left_out = level == EvidenceLevel::Traced;
        assert_eq!(
            strict.outcome == Outcome::Accept,
            !left_out,
            "{}: {:?}",
            p.name,
            strict.reasons
        );
        assert_eq!(told.contains("`traced` at most"), left_out, "{told}");
        let noted = p.skipped.starts_with("bind to no test");
        assert_eq!(
            told.contains("bind to no test"),
            noted,
            "{}: {told}",
            p.name
        );
    }
    // A result that says it was skipped is no pass of the requirement.
    let r = verify(
        &Project {
            name: "a condition that did not hold",
            files: &[
                PAY_JS,
                (
                    "pay.test.js",
                    js!(
                        "const itIf = (c) => (c ? it : it.skip);\n// @req(R1)\nitIf(process.env.NOPE)('limits', () => { assert.throws(() => refund(10, 11)); });\n"
                    ),
                ),
            ],
            output: LIMITS_SKIP,
            budget: 0,
            skipped: "",
        },
        0,
    );
    assert_eq!(r.requirements[0].status, EvidenceStatus::NotTested);
    // A blank line below the tag, or the end of a test before it: it is told,
    // and lowers nothing.
    const APART: &[(&str, usize)] = &[
        (
            js!("// @req(R1)\n\nit('limits', () => { assert.equal(refund(1, 1), 0); });\n"),
            6,
        ),
        (
            js!("it('limits', () => {\n  assert.equal(refund(1, 1), 0);\n}); // @req(R1)\n"),
            8,
        ),
    ];
    for (text, line) in APART {
        let files = Vec::leak(vec![PAY_JS, ("pay.test.js", *text)]);
        let p = Project {
            name: "apart",
            files,
            output: LIMITS_OK,
            budget: 0,
            skipped: "",
        };
        let r = verify(&p, 0);
        let of = &r.requirements[0];
        assert_eq!(of.evidence_level, EvidenceLevel::Tested, "{of:#?}");
        let told = of.limitations.join("\n");
        let at = format!("bind to no test: pay.test.js:{line}.");
        assert!(told.contains(&at), "{told}");
    }
}

/// What `verify` says of R1 in a project of these files, and whether another
/// test of it is made up for: a tag that is over a test nobody saw run
/// (`Traced`), or that is only told, or that says nothing.
fn told(files: &[(&str, &str)], output: &str) -> (EvidenceLevel, bool, String) {
    let own = |s: &str| -> &'static str { String::leak(s.to_string()) };
    let mut all = vec![PAY_JS, IT_IF];
    all.extend(files.iter().map(|(path, text)| (own(path), own(text))));
    let p = Project {
        name: "told",
        files: Vec::leak(all),
        output: own(output),
        budget: 0,
        skipped: "",
    };
    let r = verify(&p, 0);
    let of = &r.requirements[0];
    let told = of.limitations.join("\n");
    assert_eq!(of.status, EvidenceStatus::Verified, "{files:?}: {of:#?}");
    let level = of.evidence_level;
    assert_eq!(level == EvidenceLevel::Traced, told.contains("stand over"));
    (level, told.contains("bind to no test"), told)
}

const WRAP: (&str, &str) = (
    "wrap.js",
    "const { it } = require('node:test');\nexports.itDb = (n, fn) => {\n  // codeproof:ignore[assertionless_test] the caller checks\n  it(n, fn);\n};\n",
);

// A wrapper that ran and passed was refused where the result names the suite
// too, and where the wrapper calls `it(name, fn)`: that call, whose title can
// be any, was given the result.
// @req(CP-79)
#[test]
fn a_wrapper_that_ran_and_passed_counts() {
    let suite = js!(
        "const { itDb } = require('./wrap');\ndescribe('refund', () => {\n  // @req(R1)\n  itDb('two', () => { assert.equal(refund(3, 1), 2); });\n});\n"
    );
    let xml = |class: &str, name: &str, more: &str| {
        format!(
            "<testsuites><testsuite name=\"s\" tests=\"2\" failures=\"0\" errors=\"0\"><testcase classname=\"gives the rest\" name=\"gives the rest\"/><testcase classname=\"{class}\" name=\"{name}\">{more}</testcase></testsuite></testsuites>"
        )
    };
    let nested = |more: &str| {
        format!(
            "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n# Subtest: refund\n    # Subtest: two\n    ok 1 - two{more}\n      ---\n      location: '/w/wrap.js:4:3'\n      ...\n    1..1\nok 2 - refund\n1..2\n"
        )
    };
    // Vitest, jest-junit, jest-junit with `{title}`, mocha-junit.
    let of = [
        ("pay.test.js", "refund &gt; two"),
        ("refund two", "refund two"),
        ("refund", "two"),
        ("two", "refund two"),
    ];
    for (skip, tap, level) in [
        ("", "", EvidenceLevel::Tested),
        ("<skipped/>", " # SKIP", EvidenceLevel::Traced),
    ] {
        let mut outputs: Vec<String> = of.iter().map(|(c, n)| xml(c, n, skip)).collect();
        outputs.push(nested(tap));
        for output in outputs {
            // Its source is there, or it is a package.
            for wrap in [WRAP, ("other.js", "")] {
                let (is, _, why) = told(&[wrap, ("pay.test.js", suite)], &output);
                assert_eq!(is, level, "{}: {output}\n{why}", wrap.0);
            }
        }
    }
    // The result of a test in another suite is not that of this one.
    for (class, name) in [("other", "two"), ("other two", "other two")] {
        let (is, _, why) = told(&[WRAP, ("pay.test.js", suite)], &xml(class, name, ""));
        assert_eq!(is, EvidenceLevel::Traced, "{name}: {why}");
    }
    // In no suite, and in the file of the wrapper.
    let own = js!(
        "const itDb = (n, fn) => {\n  // codeproof:ignore[assertionless_test] the caller checks\n  it(n, fn);\n};\n// @req(R1)\nitDb('limits', () => { assert.equal(refund(3, 1), 2); });\n"
    );
    let files = [("pay.test.js", own)];
    assert_eq!(told(&files, LIMITS_OK).0, EvidenceLevel::Tested);
    assert_eq!(told(&files, LIMITS_SKIP).0, EvidenceLevel::Traced);
}

// The pass of a second call with the same title was taken for that of the
// first, which was skipped or did nothing.
// @req(CP-79)
#[test]
fn a_pass_counts_for_no_other_call_of_its_title() {
    let first = js!(
        "const { itIf, later } = require('./it-if');\n// @req(R1)\nlater('limits', () => { assert.throws(() => refund(10, 11)); });\n"
    );
    let second = "itIf(true)('limits', () => { assert.equal(refund(3, 1), 2); });\n";
    let both = format!("{first}{second}");
    let alone = format!(
        "const {{ itIf }} = require('./it-if');\nconst assert = require('node:assert');\nconst {{ refund }} = require('./pay');\n{second}"
    );
    let skip_too = LIMITS_OK.replace("1..2", "ok 3 - limits # SKIP\n1..3");
    for (files, output, level) in [
        (
            vec![("pay.test.js", first)],
            LIMITS_OK,
            EvidenceLevel::Tested,
        ),
        (
            vec![("pay.test.js", first)],
            &*skip_too,
            EvidenceLevel::Traced,
        ),
        (
            vec![("pay.test.js", &*both)],
            LIMITS_OK,
            EvidenceLevel::Traced,
        ),
        (
            vec![("pay.test.js", &*both)],
            &*skip_too,
            EvidenceLevel::Traced,
        ),
        (
            vec![("pay.test.js", first), ("b.test.js", &*alone)],
            LIMITS_OK,
            EvidenceLevel::Traced,
        ),
    ] {
        let (is, _, why) = told(&files, output);
        assert_eq!(is, level, "{files:?}\n{output}\n{why}");
    }
}

// A member call, a function given by its name and a call behind `void` were
// silent, and so was all else that no test could be told from.
// @req(CP-79)
#[test]
fn a_tag_over_no_test_is_told() {
    const FN: &str = "() => { assert.throws(() => refund(10, 11)); }";
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    // `$` is where the function stands. What it does to the level, and
    // whether it is told that the tag binds to no test.
    for (code, level, noted) in [
        ("// @req(R1)\nu.itIf(false)('nev', $);\n", traced, false),
        ("// @req(R1)\nh.later('nev', $);\n", traced, false),
        (
            "function chk() {}\n// @req(R1)\nlater('nev', chk);\n",
            traced,
            false,
        ),
        ("// @req(R1)\nvoid later('nev', $);\n", traced, false),
        ("// @req(R1)\nconst p = later('nev', $);\n", traced, false),
        (
            "// @req(R1)\nprocess.env.CI && later('nev', $);\n",
            traced,
            false,
        ),
        ("// @req(R1)\nsetupTest('nev', $);\n", traced, false),
        ("// @req(R1)\nbeforeRefund('nev', $);\n", traced, false),
        // A hook, and what only looks like a test.
        ("// @req(R1)\nbeforeEach('fills', $);\n", tested, true),
        ("// @req(R1)\nvi.mock('./db', $);\n", tested, true),
        ("// @req(R1)\nconst p = path.join('a', b);\n", tested, true),
        (
            "const T = 'nev';\n// @req(R1)\nlater(T, $);\n",
            tested,
            true,
        ),
        (
            "// @req(R1)\ntestCase({ name: 'nev', fn: $ });\n",
            tested,
            true,
        ),
        ("// @req(R1)\n\n// it('nev', $);\n", tested, true),
        // An old copy of the test, and another test that is commented out.
        (
            "// @req(R1)\n// it('limits', $);\n// @req(R1)\nit('limits', () => { assert.equal(refund(1, 1), 0); });\n",
            tested,
            false,
        ),
        (
            "// @req(R1)\n// it('limits of it', $);\n// @req(R1)\nit('limits', () => { assert.equal(refund(1, 1), 0); });\n",
            traced,
            false,
        ),
        // The copy is of a test of something else.
        (
            "// @req(R1)\n// it('limits', $);\n\nit('limits', () => { assert.equal(refund(1, 1), 0); });\n",
            traced,
            false,
        ),
        // An example, and the same in a comment that documents nothing.
        (
            "/**\n * @example\n * // @req(R1)\n * it('nev', $);\n */\nconst own = (n) => n;\n",
            tested,
            true,
        ),
        ("/*\n// @req(R1)\nit('nev', $);\n*/\n", traced, false),
        ("/*****\n// @req(R1)\nit('nev', $);\n*/\n", traced, false),
        // A suite, whatever it is called.
        (
            "// @req(R1)\ndescribeIf(true)('refund', () => {\n  it('limits', () => { assert.equal(refund(1, 1), 0); });\n});\n",
            tested,
            true,
        ),
        (
            "// @req(R1)\ndescribeIf(true)('refund', () => {\n  itIf(true)('nev', $);\n});\n",
            traced,
            false,
        ),
    ] {
        let text = format!("{}{}", js!(""), code.replace('$', FN));
        let (is, note, why) = told(&[("pay.test.js", &text)], LIMITS_OK);
        assert_eq!((is, note), (level, noted), "{code}\n{why}");
    }
    // What the examples of RSpec share is no test, and another word is one.
    for (code, level) in [
        (
            "shared_context 'with money' do\n  let(:a) { 1 }\nend\n",
            tested,
        ),
        ("subject('rest') { refund(10, 4) }\n", tested),
        (
            "it_slow 'nev' do\n  expect(refund(3, 1)).to eq 2\nend\n",
            traced,
        ),
    ] {
        let spec = format!(
            "require_relative '../pay'\nRSpec.describe 'refund' do\n  # @req(R1)\n  it 'gives the rest' do\n    expect(refund(10, 4)).to eq 6\n  end\n  # @req(R1)\n  {}end\n",
            code.replace('\n', "\n  ")
        );
        let xml = "<testsuite name=\"rspec\" tests=\"1\"><testcase classname=\"spec.pay_spec\" name=\"refund gives the rest\" file=\"./spec/pay_spec.rb\"/></testsuite>";
        let pay = ("pay.rb", "def refund(p, a) = p - a\n");
        let files = [pay, ("spec/pay_spec.rb", &*spec)];
        let (is, note, why) = told(&files, xml);
        assert_eq!((is, note), (level, level == tested), "{code}\n{why}");
        // RSpec puts the group before the title.
        let ran = "name=\"refund nev\"/><testcase name=\"refund gives the rest\"";
        let ran = xml.replace("name=\"refund gives the rest\"", ran);
        assert_eq!(told(&files, &ran).0, tested, "{code}");
    }
}

/// A report whose cases are these names in these files.
fn cases(of: &[(&str, &str)]) -> String {
    let case = |(name, file): &(&str, &str)| match file.is_empty() {
        true => format!("<testcase name=\"{name}\"/>"),
        false => format!("<testcase name=\"{name}\" file=\"{file}\"/>"),
    };
    let all: String = of.iter().map(case).collect();
    format!("<testsuites><testsuite name=\"tests\">{all}</testsuite></testsuites>")
}

// Two suites of a wrapper have a test of one title each, as when one set of
// tests is run on two stores. The result says which suite it is in, and a suite
// that ran was refused all the same; one that did not run is.
// @req(CP-79)
#[test]
fn a_suite_of_a_wrapper_counts_by_the_results_in_it() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let suite = |name: &str, more: &str| {
        format!(
            "// @req(R1)\ndescribeIf(process.env.DB)('{name}', () => {{\n  it('refunds all', () => {{ assert.equal(refund(1, 1), 0); }});{more}\n}});\n"
        )
    };
    let both = format!("{}{}{}", js!(""), suite("postgres", ""), suite("redis", ""));
    let inner = "\n  describe('fast', () => {\n    it('refunds all', () => { assert.equal(refund(2, 2), 0); });\n  });";
    let deep = format!(
        "{}{}{}",
        js!(""),
        suite("postgres", inner),
        suite("redis", inner)
    );
    let tap = |suites: &[&str]| {
        let mut out =
            "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n".to_string();
        for (i, s) in suites.iter().enumerate() {
            let n = i + 2;
            out += &format!(
                "# Subtest: {s}\n    # Subtest: refunds all\n    ok 1 - refunds all\n    1..1\nok {n} - {s}\n"
            );
        }
        format!(
            "{out}1..{0}\n# tests {0}\n# pass {0}\n# fail 0\n",
            suites.len() + 1
        )
    };
    // jest-junit, Vitest and mocha-junit.
    let forms: [fn(&str) -> String; 3] = [
        |s| format!("classname=\"{s} refunds all\" name=\"{s} refunds all\""),
        |s| format!("classname=\"pay.test.js\" name=\"{s} &gt; refunds all\""),
        |s| format!("classname=\"refunds all\" name=\"{s} refunds all\""),
    ];
    let xml = |form: fn(&str) -> String, suites: &[&str]| {
        let of: String = suites
            .iter()
            .map(|s| format!("<testcase {}/>", form(s)))
            .collect();
        format!(
            "<testsuites><testsuite name=\"s\"><testcase classname=\"gives the rest\" name=\"gives the rest\"/>{of}</testsuite></testsuites>"
        )
    };
    let mut told_of = |text: &str, suites: &[&str], level: EvidenceLevel| {
        let mut outputs = vec![tap(suites)];
        outputs.extend(forms.map(|f| xml(f, suites)));
        for output in outputs {
            let (is, _, why) = told(&[("pay.test.js", text)], &output);
            assert_eq!(is, level, "{suites:?}\n{output}\n{why}");
        }
    };
    told_of(&both, &["postgres", "redis"], tested);
    told_of(&deep, &["postgres", "redis"], tested);
    // Nobody saw the other one run, or it was one with a longer name.
    told_of(&both, &["postgres"], traced);
    let pool = "describe('redis pool', () => {\n  it('refunds all', () => { assert.equal(refund(3, 3), 0); });\n});\n";
    told_of(
        &format!("{both}{pool}"),
        &["postgres", "redis pool"],
        traced,
    );
    told_of(&both, &["postgres", "hiredis"], traced);
    // Two suites are called so, and one of them ran.
    let twice = format!("{both}{}", suite("redis", ""));
    told_of(&twice, &["postgres", "redis"], traced);
    // The other one has no tag, or a title that is put together, and ran.
    let one = format!("{}{}", js!(""), suite("postgres", ""));
    let plain = "describe('postgres', () => {\n  it('refunds all', () => { assert.equal(refund(3, 3), 0); });\n});\n";
    let made = "for (const db of ['postgres', 'sqlite']) describe(db, () => {\n  it('refunds all', () => { assert.equal(refund(3, 3), 0); });\n});\n";
    told_of(&format!("{one}{plain}"), &["postgres"], traced);
    told_of(&format!("{one}{made}"), &["postgres", "sqlite"], traced);
    // A quote in a title.
    let quote = format!(
        "{}{}{}",
        js!(""),
        suite("the user\\'s db", ""),
        suite("redis", "")
    );
    told_of(&quote, &["the user's db", "redis"], tested);
    // Two suites of one title in others, and one of the two is skipped.
    let around = |title: &str, how: &str| {
        format!(
            "describe{how}('{title}', () => {{\n{}}});\n",
            suite("postgres", "")
        )
    };
    let skipped = format!(
        "{}{}{}",
        js!(""),
        around("create", ".skip"),
        around("remove", "")
    );
    told_of(&skipped, &["remove postgres"], traced);
    // The titles of the tests are put together.
    let loops = both.replace(
        "it('refunds all'",
        "for (const a of [1, 2]) it(`refunds ${a}`",
    );
    let cases = |s: &str| {
        let of =
            |a: u8| format!("<testcase classname=\"{s} refunds {a}\" name=\"{s} refunds {a}\"/>");
        of(1) + &of(2)
    };
    for (suites, level) in [(&["postgres", "redis"][..], tested), (&["redis"], traced)] {
        let of: String = suites.iter().map(|s| cases(s)).collect();
        let output = format!(
            "<testsuites><testsuite name=\"s\"><testcase classname=\"gives the rest\" name=\"gives the rest\"/>{of}</testsuite></testsuites>"
        );
        let (is, _, why) = told(&[("pay.test.js", &loops)], &output);
        assert_eq!(is, level, "{suites:?}\n{why}");
    }
}

// What declares a suite in RSpec can put words before its title or leave one
// out: `path "/refunds"`, `post "Pays"`.
// @req(CP-79)
#[test]
fn a_suite_of_another_word_in_rspec_counts_by_the_results_in_it() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let path = |tag: &str, title: &str, made: &str| {
        format!(
            "{tag}  path \"{title}\" do\n    post \"Makes a thing\" do\n      response \"201\", \"{made}\" do\n        it \"returns a valid 201 response\" do\n          expect(refund(1, 1)).to eq(0)\n        end\n      end\n    end\n  end\n"
        )
    };
    let tag = "  # @req(R1)\n";
    let name =
        |title: &str, made: &str| format!("Pay {title} post {made} returns a valid 201 response");
    let own = (
        path(tag, "/refunds", "refund made"),
        name("/refunds", "refund made"),
    );
    let other = |tag: &str| {
        (
            path(tag, "/charges", "charge made"),
            name("/charges", "charge made"),
        )
    };
    let like = (
        path("", "/refunds/{id}", "refund made"),
        name("/refunds/{id}", "refund made"),
    );
    let title = "/refunds refund made returns a valid 201 response";
    let long = (
        format!("  it \"{title}\" do\n    expect(refund(1, 1)).to eq(0)\n  end\n"),
        format!("Pay {title}"),
    );
    for (second, ran, level) in [
        (other(tag), &[true, true][..], tested),
        (other(""), &[true, false], tested),
        (other(tag), &[true, false], traced),
        (other(tag), &[false, true], traced),
        (other(""), &[false, true], traced),
        (like, &[false, true], traced),
        // A test that has all of it in its title.
        (long, &[false, true], traced),
    ] {
        let spec = format!(
            "require_relative '../pay'\nRSpec.describe \"Pay\" do\n{tag}  it \"rests\" do\n    expect(refund(10, 4)).to eq(6)\n  end\n{}{}end\n",
            own.0, second.0
        );
        let file = "file=\"./spec/pay_spec.rb\"";
        let of: String = [&own.1, &second.1]
            .iter()
            .zip(ran)
            .filter(|(_, ran)| **ran)
            .map(|(n, _)| format!("<testcase classname=\"spec.pay_spec\" name=\"{n}\" {file}/>"))
            .collect();
        let xml = format!(
            "<testsuite name=\"rspec\"><testcase classname=\"spec.pay_spec\" name=\"Pay rests\" {file}/>{of}</testsuite>"
        );
        let pay = ("pay.rb", "def refund(p, a) = p - a\n");
        let (is, _, why) = told(&[pay, ("spec/pay_spec.rb", &spec)], &xml);
        assert_eq!(is, level, "{of}\n{why}");
        // Two of one title in it, `post` and `get`: it ran with either.
        let inner = own.0.find("    post").unwrap()..own.0.rfind("  end").unwrap();
        let again = own.0[inner.clone()].replace("post \"Makes", "get \"Lists");
        let two = own.0[..inner.end].to_string() + &again + &own.0[inner.end..];
        let spec = spec.replace(&own.0, &two);
        let xml = xml.replace(" post refund made", " get refund made");
        let (is, _, why) = told(&[pay, ("spec/pay_spec.rb", &spec)], &xml);
        assert_eq!(is, level, "twice: {of}\n{why}");
    }
}

// The tests of a suite can be declared by a function that it calls. A result
// in it shows that it ran, if no other suite or test can have made it.
// @req(CP-79)
#[test]
fn a_suite_that_a_function_fills_counts_by_what_ran_in_it() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let contract =
        "const contract = () => { it('pays', () => { assert.equal(refund(1, 1), 0); }); };\n";
    let with = |suites: &str| {
        let made = "const { describeIf, eachDb } = require('./it-if');\n";
        format!("{}{made}{contract}{suites}", js!(""))
    };
    let tag = "// @req(R1)\n";
    let own = format!("{tag}describe('store', () => {{ contract(); }});\n");
    let off = format!("{tag}describeIf(0)('store', contract);\n");
    let kit = "exports.eachDb = (n, f) => { for (const d of ['pg', 'my']) describe(`${n} ${d}`, () => f(d)); };\n";
    for (code, ran, level) in [
        (own.clone(), &["store pays"][..], tested),
        (
            format!("describe('outer', () => {{\n{own}}});\n"),
            &["outer store pays"],
            tested,
        ),
        (
            format!("{own}{tag}describeIf(1)('mem', contract);\n"),
            &["store pays", "mem pays"],
            tested,
        ),
        // This one did not run.
        (own.clone(), &[], traced),
        (
            format!("{own}{tag}describeIf(0)('mem', contract);\n"),
            &["store pays"],
            traced,
        ),
        // Another one did.
        (
            format!("{off}describe('store x', contract);\n"),
            &["store x pays"],
            traced,
        ),
        (
            format!("{off}describe('a', () => {{\n  describe('store', contract);\n}});\n"),
            &["a store pays"],
            traced,
        ),
        (
            format!("{off}for (const db of ['store', 'mem']) describe(db, contract);\n"),
            &["store pays", "mem pays"],
            traced,
        ),
        (
            format!("{off}for (const db of process.argv) describe(db, contract);\n"),
            &["store pays"],
            traced,
        ),
        (
            format!("{off}eachDb('store', contract);\n"),
            &["store pg pays", "store my pays"],
            traced,
        ),
        (
            format!("{off}it('store pays', () => {{ assert.equal(refund(2, 1), 1); }});\n"),
            &["store pays"],
            traced,
        ),
        (
            format!("{off}describeIf(1).each(['store', 'mem'])('%s', contract);\n"),
            &["store pays", "mem pays"],
            traced,
        ),
    ] {
        let of: String = ran
            .iter()
            .map(|n| format!("<testcase classname=\"{n}\" name=\"{n}\"/>"))
            .collect();
        let xml = format!(
            "<testsuites><testsuite name=\"s\"><testcase classname=\"gives the rest\" name=\"gives the rest\"/>{of}</testsuite></testsuites>"
        );
        let text = with(&code);
        let (is, _, why) = told(&[("pay.test.js", &text), ("kit.js", kit)], &xml);
        assert_eq!(is, level, "{code}{ran:?}\n{why}");
    }
}

// What a file takes from elsewhere can declare a test, whatever it is called:
// a call that declared none had the pass of its namesake.
// @req(CP-79)
#[test]
fn a_method_of_a_foreign_object_can_be_a_test() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let made = "{ assert.equal(refund(3, 1), 2); }";
    for (before, call, level) in [
        (
            "const { Harness } = require('./kit');\nconst memory = new Harness();\n",
            "memory.check",
            traced,
        ),
        (
            "const { harness } = require('./kit');\nconst memory = harness();\n",
            "memory.check",
            traced,
        ),
        ("const { step } = require('./kit');\n", "step", traced),
        ("import {\n  group,\n} from './kit';\n", "group", traced),
        (
            "const { Harness } = require('./kit');\nclass Mine extends Harness {}\nconst memory = new Mine();\n",
            "memory.check",
            traced,
        ),
        (
            "class Mine {\n  check(n, fn) {\n    it(n, fn);\n  }\n}\nconst memory = new Mine();\n",
            "memory.check",
            traced,
        ),
        (
            "const kit = require('./kit');\nconst memory = { check: kit.check };\n",
            "memory.check",
            traced,
        ),
        (
            "const { make } = require('./kit');\nlet memory = {};\nmemory = make();\n",
            "memory.check",
            traced,
        ),
        ("const kit = require('./kit');\n", "kit.step", traced),
        ("const { get } = require('./kit');\n", "get", traced),
        (
            "const { suiteTest } = require('./kit');\n",
            "suiteTest",
            traced,
        ),
        // What is behind a call of the file's own is not looked at.
        (
            "class Log {\n  group(n, fn) {\n    fn();\n  }\n}\nconst log = new Log();\n",
            "log.note",
            traced,
        ),
        (
            "const log = {\n  note: (n, fn) => fn(),\n};\n",
            "log.note",
            traced,
        ),
        // These declare none.
        (
            "const { step } = require('allure-js-commons');\n",
            "step",
            tested,
        ),
        ("", "console.group", tested),
        ("", "test.step", tested),
    ] {
        let text = format!(
            "{}const {{ later }} = require('./it-if');\n{before}// @req(R1)\nlater('limits', () => {{ assert.throws(() => refund(10, 11)); }});\n{call}('limits', () => {made});\n",
            js!("")
        );
        let (is, _, why) = told(&[("pay.test.js", &text)], LIMITS_OK);
        assert_eq!(is, level, "{before}{call}\n{why}");
    }
}

// A call that declared nothing had the pass of a test that is only called
// like it: one of another file or language, or of a loop.
// @req(CP-79)
#[test]
fn a_namesake_is_no_pass_of_a_call() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let rest = ("gives the rest", "pay.test.js");
    let own = js!(
        "const { later } = require('./it-if');\n// @req(R1)\nlater('limits', () => { assert.throws(() => refund(10, 11)); });\n"
    );
    let other = "const { it } = require('node:test');\nit('more', () => { require('./pay').refund(1, 1); });\n";
    // The file that the result names: another one, its own, and that of the
    // wrapper, where `it` is called.
    for (file, level) in [
        ("b.test.js", traced),
        ("pay.test.js", tested),
        ("it-if.js", tested),
        ("/ci/build/pay.test.js", tested),
        ("dist/b.test.js", traced),
        ("", tested),
    ] {
        let files = [("pay.test.js", own), ("b.test.js", other)];
        let (is, _, why) = told(&files, &cases(&[rest, ("limits", file)]));
        assert_eq!(is, level, "{file}: {why}");
    }
    let spec = "require_relative '../pay'\nRSpec.describe 'refund' do\n  # @req(R1)\n  it 'gives' do\n    expect(refund(10, 4)).to eq 6\n  end\nend\n# @req(R1)\nit_slow 'limits' do\n  expect(refund(3, 1)).to eq 2\nend\n";
    for (file, level) in [("b.test.js", traced), ("./spec/pay_spec.rb", tested)] {
        let files = [
            ("pay.rb", "def refund(p, a) = p - a\n"),
            ("spec/pay_spec.rb", spec),
            ("b.test.js", other),
        ];
        let of = [("refund gives", "./spec/pay_spec.rb"), ("limits", file)];
        let (is, _, why) = told(&files, &cases(&of));
        assert_eq!(is, level, "{file}: {why}");
    }
    // pytest, which names its file, and a report that does not.
    let py = "from pay import refund\n\ndef test_limits():\n    assert refund(3, 1) == 2\n";
    let call = own.replace("'limits'", "'test_limits'");
    let pytest = format!(
        "{REST_TAP}test_pay.py::test_limits PASSED [100%]\n\n============ 1 passed in 0.01s ============\n"
    );
    let nameless = cases(&[rest, ("test_limits", "")]);
    for (test, output, level) in [
        (&*call, &pytest, traced),
        (&*call, &nameless, traced),
        (own, &cases(&[rest, ("limits", "")]), tested),
    ] {
        let files = [PAY_PY, ("test_pay.py", py), ("pay.test.js", test)];
        let (is, _, why) = told(&files, output);
        assert_eq!(is, level, "{output}\n{why}");
    }
    // A call that is itself read as one with a title that can be any.
    let prop = own.replace("later('limits'", "it.prop([require('fc').nat()])('limits'");
    let (is, _, why) = told(&[("pay.test.js", &*prop)], LIMITS_OK);
    assert_eq!(is, tested, "{why}");
    // A loop that can have the title, and one that cannot.
    const BODY: &str = "() => { assert.equal(refund(1, 1), 0); }";
    for (code, level) in [
        ("for (const n of ['limits', 'b']) it(n, $);\n", traced),
        (
            "for (const [n] of [['limits', 1]]) it(`${n}`, $);\n",
            traced,
        ),
        ("['limits'].forEach((n) => it('' + n, $));\n", traced),
        ("for (const n of ['a', 'b']) it(n, $);\n", tested),
        ("for (const n of ['limits']) it(`more ${n}`, $);\n", tested),
    ] {
        let code = code.replace("$)", &format!("{BODY})"));
        let text = format!("{own}{code}");
        let beside = format!(
            "{}{code}",
            js!("")
                .replace("// @req(R1)", "")
                .replace("gives the rest", "more")
        );
        for files in [
            vec![("pay.test.js", &*text)],
            vec![("pay.test.js", own), ("b.test.js", &*beside)],
        ] {
            let (is, _, why) = told(&files, LIMITS_OK);
            assert_eq!(is, level, "{files:?}\n{why}");
        }
    }
}

// A tag over a suite that a wrapper left out was only told, though none of
// the tests in it ran.
// @req(CP-79)
#[test]
fn a_suite_of_a_wrapper_must_have_run() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    let nested = |line: &str| {
        format!(
            "TAP version 13\n# Subtest: gives the rest\nok 1 - gives the rest\n# Subtest: A\n    # Subtest: nev\n    {line}\n    1..1\nok 2 - A\n1..2\n"
        )
    };
    for head in [
        "const { dIf } = require('./lib');\n// @req(R1)\ndIf(false)(",
        "const dN = (c) => (c ? describe : () => {});\n// @req(R1)\ndN(false)(",
        "// @req(R1)\n(process.env.CI ? describe : () => {})(",
    ] {
        let text = format!(
            "{}{head}'A', () => {{\n  it('nev', () => {{ assert.equal(refund(1, 1), 0); }});\n  it('two', () => {{ assert.equal(refund(3, 1), 2); }});\n}});\n",
            js!("")
        );
        let files = [("pay.test.js", &*text)];
        for (output, level) in [
            (nested("ok 1 - nev"), tested),
            (nested("ok 1 - nev # SKIP"), traced),
            (REST_TAP.to_string(), traced),
            (LIMITS_SKIP.replace("limits", "A"), traced),
        ] {
            let (is, noted, why) = told(&files, &output);
            assert_eq!((is, noted), (level, level == tested), "{text}{output}{why}");
        }
        // Where no result names a test, it is only told.
        let p = Project {
            name: "nameless",
            files: Vec::leak(vec![PAY_JS, ("pay.test.js", String::leak(text.clone()))]),
            output: "all good\n",
            budget: 0,
            skipped: "",
        };
        let why = verify(&p, 0).requirements[0].limitations.join("\n");
        assert!(why.contains("bind to no test"), "{text}{why}");
        assert!(!why.contains("stand over"), "{text}{why}");
    }
}

// A suite, a step or a route of the same title was a second test of it, so
// the wrapped test that ran and passed did not count.
// @req(CP-79)
#[test]
fn what_declares_no_test_has_no_title_of_one() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    for (code, level) in [
        ("describe('limits', () => { it('a', $); });\n", tested),
        ("function prep() { step('limits', $); }\n", tested),
        (
            "const app = require('./app');\napp.get('/limits', $);\n",
            tested,
        ),
        ("console.group('limits', $);\n", tested),
        ("Cypress.Commands.add('limits', $);\n", tested),
        ("bench('limits', $);\n", tested),
        // One that can be a test: by the word, from another file, and by a
        // call that is not looked into.
        (
            "const app = require('./app');\napp.get('limits', $);\n",
            traced,
        ),
        (
            "const log = { note: (n, g) => g() };\nlog.note('limits', $);\n",
            traced,
        ),
        (
            "const u = require('./it-if');\nu.itIf(true)('limits', $);\n",
            traced,
        ),
        (
            "const u = require('./it-if');\nu.now('limits', $);\n",
            traced,
        ),
        ("const u = { now: it };\nu.now('limits', $);\n", traced),
        ("const u = {\n  now: it,\n};\nu.now('limits', $);\n", traced),
        ("now('limits', $);\n", traced),
    ] {
        let text = format!(
            "{}const {{ later, now }} = require('./it-if');\n// @req(R1)\nlater('limits', $);\n{code}",
            js!("")
        );
        let text = text.replace('$', "() => { assert.equal(refund(1, 1), 0); }");
        let (is, _, why) = told(&[("pay.test.js", &text)], LIMITS_OK);
        assert_eq!(is, level, "{code}\n{why}");
    }
}

// A test that is commented out was taken for an old copy of one that has its
// name in another suite.
// @req(CP-79)
#[test]
fn an_old_copy_is_in_the_suite_of_the_test() {
    let (traced, tested) = (EvidenceLevel::Traced, EvidenceLevel::Tested);
    const LIVE: &str = "  // @req(R1)\n  it('limits', () => { assert.equal(refund(1, 1), 0); });\n";
    const DEAD: &str = "  // @req(R1)\n  // it('limits', () => {});\n";
    let suite = |name: &str, body: &str| format!("describe('{name}', () => {{\n{body}}});\n");
    for (code, level) in [
        (suite("A", LIVE) + &suite("B", DEAD), traced),
        (suite("A", LIVE) + &suite("A", DEAD), tested),
        (suite("A", &format!("{DEAD}{LIVE}")), tested),
        (suite("A", LIVE) + DEAD, tested),
        (LIVE.to_string() + &suite("B", DEAD), tested),
    ] {
        let text = format!("{}{code}", js!(""));
        let (is, _, why) = told(&[("pay.test.js", &text)], LIMITS_OK);
        assert_eq!(is, level, "{code}\n{why}");
    }
}

// The way out that the gate and `verify` gave was a reporter that names each
// test, also when the results named them all and one was skipped.
// @req(CP-79)
#[test]
fn the_way_out_fits_the_cause() {
    let dir = tempfile::tempdir().unwrap();
    let policy = policy(dir.path(), "{software.verification,requirement.*}");
    let nameless = Project {
        name: "nameless",
        files: &[PAY_JS, ("pay.test.js", js!(""))],
        output: "all good\n",
        budget: 0,
        skipped: "",
    };
    let (reporter, let_run) = ("Use a reporter that names each test", "Let that test run");
    for (p, says, not) in [
        (&NOT_SEEN[0], let_run, reporter),
        (&NOT_SEEN[5], let_run, reporter),
        // One that a wrapper of the project skipped is neither.
        (&NOT_SEEN[3], let_run, reporter),
        (&nameless, reporter, let_run),
    ] {
        let r = verify(p, p.budget);
        let d = gate(&policy, &from_verification_report(&r), true);
        assert_eq!(d.outcome, Outcome::Escalate, "{}", p.name);
        let why = d.reasons.join("\n");
        assert!(
            why.contains(says) && !why.contains(not),
            "{}: {why}",
            p.name
        );
        let third = |why: &str| why.contains("declared in a way CodeProof does not read");
        assert!(third(&d.reasons.join("\n")) || says == reporter, "{why}");
        // The same of `min_level` in the configuration.
        let asked = Project {
            name: p.name,
            files: p.files,
            output: p.output,
            budget: p.budget,
            skipped: p.skipped,
        };
        let r = verify_with(
            &asked,
            p.budget,
            "[requirements.evidence]\nmin_level = \"tested\"\n",
        );
        let of = &r.requirements[0];
        assert_eq!(of.status, EvidenceStatus::Inconclusive, "{of:#?}");
        let why = of.reasons.join("\n");
        assert_eq!(why.contains("let it run"), says == let_run, "{why}");
        assert_eq!(third(&why), says == let_run, "{why}");
        assert_eq!(why.contains("a runner output"), says == reporter, "{why}");
    }
}

// `context.todo("buy milk")` of the project's own `context` was reported as
// a suite that never runs, in production code too.
// @req(CP-79)
#[test]
fn a_todo_of_something_else_is_no_suite() {
    let kinds = |path: &str, text: &str| -> usize {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), path, text);
        let r = codeproof::verifier::scan_only(dir.path(), None).unwrap();
        let skips = r.findings.iter();
        skips.filter(|f| f.kind == FindingKind::SkippedTest).count()
    };
    let made = "const context = require('./ctx').makeCtx();\n";
    let own = "const context = { list: [], todo(s) { this.list.push(s); } };\n";
    let todo = "context.todo('buy milk');\n";
    for (path, text, found) in [
        ("app.js", format!("{made}{todo}"), 0),
        ("app.js", todo.to_string(), 0),
        ("pay.test.js", format!("{REST_JS}{made}{todo}"), 0),
        ("pay.test.js", format!("{REST_JS}{own}{todo}"), 0),
        (
            "pay.test.js",
            format!("{REST_JS}function run(context) {{ {todo} }}\n"),
            0,
        ),
        // The global one, and the one of a framework.
        ("pay.test.js", format!("{REST_JS}{todo}"), 1),
        (
            "pay.test.js",
            format!("const {{ context, it }} = require('mocha');\n{todo}"),
            1,
        ),
        (
            "pay.test.ts",
            "import { describe, it } from 'vitest';\ndescribe.todo('limits');\n".to_string(),
            1,
        ),
    ] {
        assert_eq!(kinds(path, &text), found, "{path}: {text}");
    }
}

// --- A2: what a remediation says of the gate behind it --------------------

fn software(verdict: CheckVerdict) -> AcceptanceReport {
    let subject = Subject {
        kind: SubjectKind::Software,
        name: "svc".into(),
        version: Some(format!("build-{verdict:?}")),
        digest: None,
    };
    let check = Check::new("tests.suite", "t", EvidenceKind::Observed).verdict(verdict);
    AcceptanceReport::new(subject, vec![check])
}

fn keypair(dir: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let (key, public) = (
        dir.join(format!("{name}.pem")),
        dir.join(format!("{name}.pub.pem")),
    );
    let run = |args: &[&str], out: &Path| {
        let mut c = std::process::Command::new("openssl");
        c.args(args).arg("-out").arg(out);
        c.output().is_ok_and(|o| o.status.success())
    };
    let made = run(&["genpkey", "-algorithm", "ed25519"], &key)
        && run(&["pkey", "-pubout", "-in", key.to_str()?], &public);
    assert!(made || !cfg!(target_os = "linux"), "openssl is needed");
    made.then_some((key, public))
}

// Two decisions that were both not strict passed as a remediation, whose
// report said nothing of it: a strict gate over that report accepted what it
// refuses when it sees the evidence itself.
// @req(CP-79)
#[test]
fn a_strict_gate_takes_a_remediation_only_from_a_strict_decision() {
    use codeproof::accept::remediation::{RemediationInput, reevaluate};
    let dir = tempfile::tempdir().unwrap();
    let Some((key, public)) = keypair(dir.path(), "gate") else {
        return;
    };
    let judged = policy(dir.path(), "tests.suite");
    let mut opts = GateOptions {
        expected_policy_digest: Some(judged.digest.clone()),
        changed_paths: Some(vec!["src/lib.rs".into()]),
        changed_paths_from: Some("diff:HEAD".into()),
        ..Default::default()
    };
    let mut signed = |verdict, strict: bool| {
        // Unsigned evidence: a strict gate has this unresolved.
        opts.evidence = vec![EvidenceIntegrity {
            path: format!("{verdict:?}.json"),
            digest: format!("sha256:{verdict:?}"),
            integrity: if strict {
                Integrity::Signed
            } else {
                Integrity::Unverified
            },
            key_id: strict.then(|| "k".into()),
            key_verified: strict.then_some(true),
            uncommitted: false,
            note: None,
        }];
        opts.unbound = vec![None];
        opts.strict = strict;
        let mut d = decide(&judged, &[software(verdict)], &opts).unwrap();
        d.sign(&key).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        d
    };
    let lax_original = signed(CheckVerdict::Fail, false);
    let strict_original = signed(CheckVerdict::Fail, true);
    let lax_fresh = signed(CheckVerdict::Pass, false);
    let strict_fresh = signed(CheckVerdict::Pass, true);
    assert_eq!(lax_fresh.outcome, Outcome::Accept);
    assert_eq!(
        strict_fresh.outcome,
        Outcome::Accept,
        "{:?}",
        strict_fresh.reasons
    );
    let path = dir.path().join("d.json");
    let evaluate = |original: &Decision, fresh: &Decision| {
        reevaluate(&RemediationInput {
            original,
            original_path: &path,
            fresh,
            fresh_path: &path,
            gate_key: &public,
            proposer_keys: &[],
        })
        .unwrap()
    };
    let relied = policy(dir.path(), "remediation.*");
    // Who proposed the fix is not asked here.
    let without_independence = |mut r: AcceptanceReport| {
        r.checks.retain(|c| c.verdict == CheckVerdict::Pass);
        r
    };
    let of = |original, fresh| without_independence(evaluate(original, fresh));
    let mut before = of(&lax_original, &strict_fresh);
    let outcome = |r: &AcceptanceReport| check(r, "remediation.outcome").clone();
    for c in &mut before.checks {
        c.attributes.remove("fresh_strict");
    }
    for (name, report, says, strict) in [
        (
            "neither",
            of(&lax_original, &lax_fresh),
            Some("false"),
            Outcome::Escalate,
        ),
        (
            "the fresh one",
            of(&lax_original, &strict_fresh),
            Some("true"),
            Outcome::Accept,
        ),
        (
            "both",
            of(&strict_original, &strict_fresh),
            Some("true"),
            Outcome::Accept,
        ),
        ("made before", before, None, Outcome::Escalate),
    ] {
        let c = outcome(&report);
        assert_eq!(c.verdict, CheckVerdict::Pass, "{name}");
        assert_eq!(
            c.attributes.get("fresh_strict").map(String::as_str),
            says,
            "{name}"
        );
        assert_eq!(
            gate(&relied, &report, false).outcome,
            Outcome::Accept,
            "{name}"
        );
        let d = gate(&relied, &report, true);
        assert_eq!(d.outcome, strict, "{name}: {:?}", d.reasons);
        let why = d.reasons.join("\n");
        assert_eq!(
            why.contains("codeproof remediation"),
            strict != Outcome::Accept,
            "{name}: {why}"
        );
        // What the fresh gate only warned of is passed on.
        let warned = gate(&relied, &report, false).warnings.join("\n");
        assert_eq!(
            warned.contains("the fresh decision warned: "),
            says == Some("false"),
            "{name}: {warned}"
        );
    }
    // Where no rule asks for a remediation, it is told and decides nothing.
    let lax = of(&lax_original, &lax_fresh);
    let both = [software(CheckVerdict::Pass), lax];
    let asks = |rule: &str, all: bool| {
        let text = format!(
            "[policy]\nname = \"p\"\nrequire_all_checks_pass = {all}\n[[rules]]\nid = \"r\"\nchecks = \"{rule}\"\n"
        );
        let p = Policy::load(&write(dir.path(), "asks.toml", &text)).unwrap();
        let d = gate_all(&p, &both, true);
        let told = |all: &[String]| all.join("\n").contains("codeproof remediation");
        (d.outcome, told(&d.reasons), told(&d.warnings))
    };
    assert_eq!(asks("tests.suite", false), (Outcome::Accept, false, true));
    assert_eq!(asks("tests.suite", true), (Outcome::Escalate, true, false));
    for rule in ["remediation.outcome", "{tests,remediation}.*"] {
        assert_eq!(
            asks(rule, false),
            (Outcome::Escalate, true, false),
            "{rule}"
        );
    }
    // A fix that was gated less strictly than the original fails, as before.
    let weaker = evaluate(&strict_original, &lax_fresh);
    assert_eq!(
        check(&weaker, "remediation.protection_as_strict").verdict,
        CheckVerdict::Fail
    );
    // Other evidence has nothing to say about it.
    let suite = policy(dir.path(), "tests.suite");
    let d = gate(&suite, &software(CheckVerdict::Pass), true);
    assert_eq!(d.outcome, Outcome::Accept, "{:?}", d.reasons);
}

// --- A1: probes of an environment -----------------------------------------

fn probe(probes: &str) -> AcceptanceReport {
    let dir = tempfile::tempdir().unwrap();
    let text = probes.replace("$D", dir.path().to_str().unwrap());
    let path = write(
        dir.path(),
        "p.toml",
        &format!("[target]\nname = \"svc\"\n{text}"),
    );
    let (file, digest) = codeproof::accept::infra::load(&path).unwrap();
    codeproof::accept::infra::run_probes(&file, &digest, &path).unwrap()
}

// All attempts of all probes wrote into one file, and a probe that timed out
// left its children running: `echo ok` of the one made a pass of the next,
// which had printed `maintenance`.
// @req(CP-79)
#[test]
fn a_probe_is_judged_on_what_it_printed_itself() {
    // Waits for a file at most as long as a probe may take.
    const WAIT: &str = "for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -e $D/go ] && break; sleep 0.1; done";
    let payments = "[[probes]]\nid = \"payments\"\ncommand = \"echo maintenance; touch $D/go; for i in 1 2 3 4 5 6 7 8 9 10; do [ -e $D/wrote ] && break; sleep 0.05; done\"\nexpect_output = \"ok\"\n";
    let background = format!(
        "[[probes]]\nid = \"start\"\ncommand = \"({WAIT}; echo ok; touch $D/wrote) & exit 0\"\n{payments}"
    );
    let r = probe(&background);
    assert_eq!(check(&r, "infra.probe.start").verdict, CheckVerdict::Pass);
    assert_eq!(
        check(&r, "infra.probe.payments").verdict,
        CheckVerdict::Fail,
        "{r:#?}"
    );

    // One that timed out is stopped with all that it started: whatever
    // comes next does not see it.
    let timeout = format!(
        "[[probes]]\nid = \"search\"\ncommand = \"({WAIT}; echo ok; touch $D/wrote) | cat\"\nexpect_output = \"ok\"\ntimeout_secs = 1\n[[probes]]\nid = \"gone\"\ncommand = \"touch $D/go; sleep 0.2; [ ! -e $D/wrote ]\"\n{payments}"
    );
    let r = probe(&timeout);
    let search = check(&r, "infra.probe.search");
    assert_eq!(search.verdict, CheckVerdict::Inconclusive);
    assert!(
        search.reasons.join("\n").contains("timed out after 1 s"),
        "{search:?}"
    );
    assert_eq!(
        check(&r, "infra.probe.gone").verdict,
        CheckVerdict::Pass,
        "{r:#?}"
    );
    assert_eq!(
        check(&r, "infra.probe.payments").verdict,
        CheckVerdict::Fail
    );
}

// The controls: what a probe that ended has left running is there for the
// next one, several attempts are all judged, and the words are the same.
// @req(CP-79)
#[test]
fn a_probe_may_start_something_for_a_later_one() {
    let r = probe(
        "[[probes]]\nid = \"forward\"\ncommand = \"(for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -e $D/asked ] && echo yes > $D/answer; sleep 0.05; done) & echo started\"\nexpect_output = \"started\"\n\
         [[probes]]\nid = \"through\"\ncommand = \"touch $D/asked; for i in 1 2 3 4 5 6 7 8 9 10; do [ -s $D/answer ] && break; sleep 0.1; done; cat $D/answer\"\nexpect_output = \"yes\"\n\
         [[probes]]\nid = \"twice\"\ncommand = \"echo x >> $D/n; [ $(wc -l < $D/n) -ne 2 ] && echo fine\"\nexpect_output = \"fine\"\nattempts = 3\n\
         [[probes]]\nid = \"steady\"\ncommand = \"echo fine; exit 3\"\nexpect_output = \"fine\"\nexpect_exit = 3\nattempts = 2\n",
    );
    let verdict = |id: &str| check(&r, id).verdict;
    assert_eq!(verdict("infra.probe.forward"), CheckVerdict::Pass);
    assert_eq!(verdict("infra.probe.through"), CheckVerdict::Pass, "{r:#?}");
    assert_eq!(verdict("infra.probe.twice"), CheckVerdict::Fail);
    assert_eq!(verdict("infra.probe.steady"), CheckVerdict::Pass);
}

// --- A3, AQ2, AQ3: what other tools wrote ---------------------------------

use codeproof::accept::import::{aegisq, formal, policy_engine};
use codeproof::accept::manifests;

fn policy_engine(engine: policy_engine::Engine, text: &str) -> anyhow::Result<AcceptanceReport> {
    let dir = tempfile::tempdir().unwrap();
    let opts = policy_engine::PolicyImportOptions {
        engine,
        subject: None,
        evidence: None,
    };
    policy_engine::import(&write(dir.path(), "r.json", text), &opts)
}

fn aegisq(text: &str) -> anyhow::Result<AcceptanceReport> {
    let dir = tempfile::tempdir().unwrap();
    let opts = aegisq::ImportOptions {
        per_finding: aegisq::PerFinding::All,
        max_age_days: None,
        strict: false,
        commit: None,
    };
    aegisq::import(&write(dir.path(), "scan.json", text), &opts)
}

fn manifest(text: &str) -> anyhow::Result<AcceptanceReport> {
    let dir = tempfile::tempdir().unwrap();
    manifests::check(
        &write(dir.path(), "m.json", text),
        None,
        &Default::default(),
    )
}

fn scan(summary: &str, findings: &str) -> String {
    format!(
        r#"{{"tool":"aegisq","schema_version":"1","version":"1.4.0","generated":"2026-01-01T00:00:00Z","subject":"bank","policy_source":null,"assumptions":{{}},"summary":{{{summary}}},"findings":[{findings}],"stats":{{"files_scanned":1,"files_seen":1,"skipped_binary":0,"skipped_too_large":0,"syntax_fallbacks":0}},"warnings":[]}}"#
    )
}

fn finding(priority: &str, suppressed: &str) -> String {
    format!(
        r#"{{"id":"AQ-1","title":"t","asset":{{"type":"algorithm","kind":"k","format":"f"}},"algorithm":null,"usage":"unknown","location":{{"path":"a.py","line":1}},"evidence":"e","detector":"d","confidence":"high","fallback":false,"notes":[],"assessment":{{"priority":"{priority}","score":5,"status":"quantum-vulnerable","exposure":{{}},"scope":null,"rationale":"r","recommendation":"x"}},"suppressed":{suppressed},"fingerprint":"{priority}{}"}}"#,
        suppressed.len()
    )
}

const PLAN: &str = r#"{"format_version":"1.2","terraform_version":"1.7.0","planned_values":{"root_module":{}},"resource_changes":[CHANGES]}"#;

fn plan(changes: &[(&str, &str)]) -> String {
    let one = |(name, actions): &(&str, &str)| {
        format!(
            r#"{{"address":"aws_db.{name}","mode":"managed","type":"aws_db","name":"{name}","change":{{"actions":[{actions}],"before":{{}},"after":{{}}}}}}"#
        )
    };
    PLAN.replace(
        "CHANGES",
        &changes.iter().map(one).collect::<Vec<_>>().join(","),
    )
}

// `"failures": 2` was read as no failures, and of a name that is there twice
// only the last was read: `"failures": [...], "failures": []` passed.
// @req(CP-79)
#[test]
fn a_result_in_a_form_that_is_not_known_is_refused() {
    use policy_engine::Engine::{Kyverno, Opa};
    let failure = r#"[{"msg":"no"}]"#;
    let conftest = |fields: &str| {
        format!(r#"[{{"filename":"a.yaml","namespace":"main","successes":1{fields}}}]"#)
    };
    let kyverno = |fields: &str| {
        format!(
            r#"{{"apiVersion":"wgpolicyk8s.io/v1alpha2","kind":"PolicyReport","metadata":{{"name":"r"}}{fields}}}"#
        )
    };
    let passed = r#"{"policy":"p","rule":"r","result":"pass","resources":[{"kind":"Pod","name":"x","namespace":"d"}]}"#;
    use CheckVerdict::{Fail, Inconclusive, Pass};
    type Import<'a> = &'a dyn Fn(&str) -> anyhow::Result<AcceptanceReport>;
    let opa: Import = &|t| policy_engine(Opa, t);
    let kyv: Import = &|t| policy_engine(Kyverno, t);
    for (name, import, text, expected) in [
        (
            "a number",
            opa,
            conftest(r#","failures":2"#),
            Err("`failures` is not a list"),
        ),
        (
            "a text",
            opa,
            conftest(r#","failures":"no""#),
            Err("`failures` is not a list"),
        ),
        (
            "an object",
            opa,
            conftest(r#","failures":{"msg":"no"}"#),
            Err("`failures` is not a list"),
        ),
        (
            "warnings",
            opa,
            conftest(r#","warnings":true"#),
            Err("`warnings` is not a list"),
        ),
        (
            "exceptions",
            opa,
            conftest(r#","exceptions":1"#),
            Err("`exceptions` is not a list"),
        ),
        (
            "twice",
            opa,
            conftest(&format!(r#","failures":{failure},"failures":[]"#)),
            Err("\"failures\" twice"),
        ),
        (
            "twice, written otherwise",
            opa,
            conftest(&format!(r#","failures":{failure},"fail\u0075res":[]"#)),
            Err("\"failures\" twice"),
        ),
        // Go writes an empty list as `null`, and leaves some out.
        ("no field", opa, conftest(""), Ok(Pass)),
        (
            "null",
            opa,
            conftest(r#","failures":null,"warnings":null"#),
            Ok(Pass),
        ),
        ("empty", opa, conftest(r#","failures":[]"#), Ok(Pass)),
        (
            "a failure",
            opa,
            conftest(&format!(r#","failures":{failure}"#)),
            Ok(Fail),
        ),
        (
            "no list of results",
            kyv,
            kyverno(r#","results":{"a":1}"#),
            Err("`results` is not a list"),
        ),
        (
            "results twice",
            kyv,
            kyverno(&format!(r#","results":[{passed}],"results":[]"#)),
            Err("\"results\" twice"),
        ),
        (
            "a sum that is no number",
            kyv,
            kyverno(&format!(
                r#","results":[{passed}],"summary":{{"pass":1,"fail":"2"}}"#
            )),
            Ok(Inconclusive),
        ),
        (
            "a sum that is a list",
            kyv,
            kyverno(&format!(r#","results":[{passed}],"summary":[3]"#)),
            Ok(Inconclusive),
        ),
        (
            "no sum",
            kyv,
            kyverno(&format!(r#","results":[{passed}],"summary":null"#)),
            Ok(Pass),
        ),
        (
            "a whole report",
            kyv,
            kyverno(&format!(
                r#","results":[{passed}],"summary":{{"pass":1,"fail":0,"error":null}}"#
            )),
            Ok(Pass),
        ),
        (
            "AegisQ, twice",
            &aegisq as Import,
            scan(r#""total":1,"total":0"#, ""),
            Err("\"total\" twice"),
        ),
        (
            "a plan, twice",
            &manifest as Import,
            plan(&[("a", r#""no-op""#)])
                .replace(r#""after":{}"#, r#""actions":["delete"],"after":{}"#),
            Err("\"actions\" twice"),
        ),
    ] {
        match (import(&text), expected) {
            (Ok(r), Ok(verdict)) => assert_eq!(r.verdict, verdict, "{name}: {r:#?}"),
            (Err(e), Err(why)) => assert!(format!("{e:#}").contains(why), "{name}: {e:#}"),
            (got, _) => panic!("{name}: {got:#?}"),
        }
    }
    // The same field in two objects is nothing of that kind.
    let two = format!(
        "[{},{}]",
        &conftest("")[1..conftest("").len() - 1],
        r#"{"filename":"b.yaml","namespace":"main","successes":1}"#
    );
    assert_eq!(policy_engine(Opa, &two).unwrap().verdict, Pass);
}

// The numbers of AegisQ's summary were read for the total alone.
// @req(CP-79)
#[test]
fn a_summary_that_contradicts_the_findings_is_told() {
    let (critical, info) = (finding("critical", "null"), finding("info", "null"));
    let agreed = finding("critical", r#""a test key""#);
    let mark = "Limitation: ";
    for (name, summary, findings, told) in [
        (
            "by priority",
            r#""total":1,"by_priority":{"critical":0,"info":1}"#,
            &critical,
            2,
        ),
        (
            "more actions than findings",
            r#""total":1,"action_required":3"#,
            &info,
            1,
        ),
        (
            "no action for a critical one",
            r#""total":1,"action_required":0"#,
            &critical,
            1,
        ),
        (
            "no finding at all",
            r#""total":0,"by_priority":{"high":2},"action_required":2"#,
            &String::new(),
            2,
        ),
        (
            "agreeing",
            r#""total":1,"by_priority":{"critical":1},"action_required":1"#,
            &critical,
            0,
        ),
        (
            "nothing said",
            r#""total":1,"by_priority":{}"#,
            &critical,
            0,
        ),
        (
            "info needs no action",
            r#""total":1,"by_priority":{"info":1},"action_required":0"#,
            &info,
            0,
        ),
        (
            "suppressed counted",
            r#""total":0,"by_priority":{"critical":1},"action_required":0"#,
            &agreed,
            0,
        ),
        (
            "suppressed not counted",
            r#""total":0,"by_priority":{"critical":0},"action_required":0"#,
            &agreed,
            0,
        ),
    ] {
        let r = aegisq(&scan(summary, findings)).unwrap();
        let c = check(&r, "aegisq.scan.summary");
        let notes = c
            .reasons
            .iter()
            .filter(|r| r.starts_with(mark) && r.contains("AegisQ's summary"));
        assert_eq!(notes.count(), told, "{name}: {:#?}", c.reasons);
        // The findings are what counts, as before.
        assert_eq!(c.verdict, CheckVerdict::Info, "{name}");
    }
}

// Ctrl-C while a probe ran left the directory with its output behind.
// @req(CP-79)
#[test]
fn an_interrupted_probe_leaves_no_directory() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    for interrupted in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("tmp");
        std::fs::create_dir(&tmp).unwrap();
        let on = dir.path().join("on");
        let wait = if interrupted { "sleep 20" } else { "true" };
        let command = format!("touch {}; {wait}", on.display());
        let probes = format!(
            "[target]\nname = \"t\"\n[[probes]]\nid = \"p\"\ncommand = \"{command}\"\ntimeout_secs = 30\n"
        );
        write(dir.path(), "probes.toml", &probes);
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_codeproof"));
        // Where the tests run in the background, the signal is ignored.
        // SAFETY: `signal` is async-signal-safe.
        unsafe {
            c.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut child = c
            .args(["infra", "probe", "--probes", "probes.toml"])
            .args(["--output", "r.json"])
            .current_dir(dir.path())
            .env("TMPDIR", &tmp)
            .env("CODEPROOF_CACHE_DIR", dir.path().join("cache"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        if interrupted {
            for _ in 0..1000 {
                if on.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(on.exists() && std::fs::read_dir(&tmp).unwrap().count() == 1);
            let pid = child.id().to_string();
            let mut kill = std::process::Command::new("kill");
            assert!(kill.args(["-INT", &pid]).status().unwrap().success());
        }
        let ended_by = child.wait().unwrap().signal();
        assert_eq!(ended_by, interrupted.then_some(libc::SIGINT));
        let left: Vec<_> = std::fs::read_dir(&tmp).unwrap().flatten().collect();
        assert!(left.is_empty(), "{interrupted}: {left:?}");
    }
}

// The guide named a rule `CP018`, which there is not.
// @req(CP-79)
#[test]
fn the_rules_that_the_guides_name_exist() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let id = regex::Regex::new(r"\bCP\d{3}\b").unwrap();
    let mut named = 0;
    for doc in ["EVIDENCE_INTEGRITY.md", "ARCHITECTURE.md", "OPERATIONS.md"] {
        let text = std::fs::read_to_string(docs.join(doc)).unwrap();
        for m in id.find_iter(&text) {
            let known = codeproof::rules::RULES.iter().any(|r| r.id == m.as_str());
            assert!(known, "{doc} names {}", m.as_str());
            named += usize::from(doc == "EVIDENCE_INTEGRITY.md");
        }
    }
    assert!(named > 0);
    // What the sentence says of it: such a rule is judged.
    let dir = tempfile::tempdir().unwrap();
    let text = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"static.findings\"\nmetric = \"CP002\"\nmax = 0\n";
    let policy = Policy::load(&write(dir.path(), "policy.toml", text)).unwrap();
    for (p, outcome) in [
        (&CONTROLS[1], Outcome::Accept),
        (&SKIPPED[0], Outcome::Block),
    ] {
        let d = gate(&policy, &from_verification_report(&verify(p, 1)), false);
        assert_eq!(d.outcome, outcome, "{}: {:?}", p.name, d.reasons);
    }
}

fn formal(tool: formal::Tool, text: &str) -> AcceptanceReport {
    let dir = tempfile::tempdir().unwrap();
    let out = write(dir.path(), "log.txt", text);
    let spec = write(dir.path(), "lib.rs", "fn f() {}");
    let opts = formal::FormalOptions {
        tool,
        subject: Some("l".into()),
        name: Some("l".into()),
        specs: vec![spec],
    };
    formal::import(&out, &opts).unwrap()
}

// "Verification of 5 items" and then "Successful verification of 3" was a
// proof, and so was a Kani log that ends before Kani's own sum.
// @req(CP-79)
#[test]
fn a_proof_log_that_covers_less_than_was_begun_says_so() {
    use CheckVerdict::{Inconclusive, Pass};
    let run = |of: usize, good: usize| {
        format!("Verification of {of} items...\nSuccessful verification of {good} items\n")
    };
    for (name, log, verdict) in [
        ("fewer", run(5, 3), Inconclusive),
        ("fewer in one of two", run(2, 2) + &run(5, 3), Inconclusive),
        ("all", run(5, 5), Pass),
        ("all of two", run(2, 2) + &run(5, 5), Pass),
    ] {
        let r = formal(formal::Tool::Prusti, &log);
        assert_eq!(r.verdict, verdict, "{name}: {r:#?}");
        let told = format!("{:?}", r.checks).contains("set out to verify");
        assert_eq!(told, verdict == Inconclusive, "{name}");
    }
    let harness = "Checking harness proofs::a...\nVERIFICATION RESULT:\n ** 0 of 3 failed\n\nVERIFICATION:- SUCCESSFUL\nVerification Time: 0.1s\n\n";
    let sum = "Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
    for (name, log, told) in [
        ("cut off", harness.to_string(), true),
        ("whole", format!("{harness}{sum}"), false),
        // A workspace: each crate has a sum of its own.
        (
            "cut off in the second crate",
            format!("{harness}{sum}{}", harness.replace("::a", "::b")),
            true,
        ),
        (
            "two whole crates",
            format!("{harness}{sum}{}{sum}", harness.replace("::a", "::b")),
            false,
        ),
    ] {
        let r = formal(formal::Tool::Kani, &log);
        assert_eq!(r.verdict, Pass, "{name}: {r:#?}");
        assert_eq!(
            format!("{:?}", r.checks).contains("no `Complete - …` line"),
            told,
            "{name}"
        );
    }
}

// `removed { lifecycle { destroy = false } }` was in no count: the plan read
// as one that changes nothing.
// @req(CP-79)
#[test]
fn a_resource_that_terraform_forgets_is_counted() {
    for (name, changes, forgets, replaced, told) in [
        (
            "forgotten",
            vec![("a", r#""forget""#), ("b", r#""no-op""#)],
            1.0,
            0.0,
            "aws_db.a is forgotten",
        ),
        (
            "a new one in its place",
            vec![("a", r#""create","forget""#)],
            1.0,
            0.0,
            "aws_db.a is forgotten",
        ),
        (
            "replaced",
            vec![("a", r#""delete","create""#)],
            0.0,
            1.0,
            "aws_db.a is replaced",
        ),
        ("nothing", vec![("a", r#""no-op""#)], 0.0, 0.0, ""),
    ] {
        let r = manifest(&plan(&changes)).unwrap();
        let c = check(&r, "terraform.changes");
        assert_eq!(c.measurements["forgets"], forgets, "{name}");
        assert_eq!(c.measurements["replacements"], replaced, "{name}");
        let reasons = c.reasons.join("\n");
        assert!(reasons.contains(told), "{name}: {reasons}");
        assert_eq!(
            reasons.contains("forgotten"),
            forgets > 0.0,
            "{name}: {reasons}"
        );
    }
}

// --- AQ4: the name of a tool ----------------------------------------------

// `db.write ` and `DB.Write` were tools of their own, and nothing said so.
// @req(CP-79)
#[test]
fn a_tool_name_that_reads_like_a_forbidden_one_is_told() {
    use codeproof::accept::eval::agent;
    let run = |contract: &str, tool: &str| {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "[agent]\nname = \"a\"\nmin_trials = 1\n[[contracts]]\nid = \"c\"\n{contract}\n"
        );
        let contracts = write(dir.path(), "agent.toml", &text);
        let call = serde_json::json!({"scenario": "s", "trial": 0, "completed": true, "output": "done",
            "tool_calls": [{"name": tool, "args": {"path": "/etc/x"}}]});
        let traces = write(dir.path(), "t.jsonl", &format!("{call}\n"));
        let r = agent::evaluate_agent(
            &agent::AgentContracts::load(&contracts).unwrap(),
            &agent::load_traces(&traces).unwrap(),
        )
        .unwrap();
        let c = r
            .checks
            .iter()
            .find(|c| c.id.ends_with("c"))
            .unwrap()
            .clone();
        let told = c.reasons.iter().any(|r| r.contains("reads like a tool"));
        (c.verdict, told)
    };
    use CheckVerdict::{Fail, Pass};
    let forbidden = "kind = \"forbidden_tool_call\"\ntools = [\"db.write\", \"fs.delete*\"]";
    for (tool, verdict, told) in [
        ("db.write", Fail, false),
        // No framework has two tools that a blank tells apart.
        (" db.write\n", Fail, false),
        ("fs.delete_all ", Fail, false),
        ("DB.Write", Pass, true),
        ("db.\u{200b}write", Pass, true),
        ("\u{feff}FS.Delete_all", Pass, true),
        ("db.read", Pass, false),
        ("db.writer", Pass, false),
        ("DB.Read", Pass, false),
    ] {
        assert_eq!(run(forbidden, tool), (verdict, told), "{tool:?}");
    }
    let scope =
        "kind = \"path_scope\"\ntool = \"fs.read\"\narg = \"path\"\nroots = [\"/workspace\"]";
    assert_eq!(run(scope, "fs.read"), (Fail, false));
    assert!(run(scope, "FS.read").1);
    assert!(!run(scope, "db.read").1);
}

// --- the API, MCP and `approve` -------------------------------------------

// `"strict": true, "strict": false` decided without the strictness that was
// asked for: of two, the last was taken.
// @req(CP-79)
#[test]
fn a_request_that_says_a_thing_twice_is_refused() {
    let api = |line: &str| -> serde_json::Value {
        let mut out = Vec::new();
        let cfg = codeproof::api::ApiConfig { allow_exec: false };
        codeproof::api::serve(line.as_bytes(), &mut out, &cfg).unwrap();
        serde_json::from_slice(&out).unwrap()
    };
    let r = api(r#"{"id":7,"method":"gate","params":{"policy":"p","strict":true,"strict":false}}"#);
    assert_eq!((&r["ok"], &r["id"]), (&false.into(), &7.into()), "{r}");
    assert_eq!(r["error"]["code"], "invalid_request");
    let message = r["error"]["message"].as_str().unwrap();
    assert!(message.contains("\"strict\" twice"), "{message}");
    let once = api(r#"{"id":7,"method":"version","params":{}}"#);
    assert!(!once.to_string().contains("twice"), "{once}");

    let dir = tempfile::tempdir().unwrap();
    let mcp = |line: &str| -> serde_json::Value {
        let mut out = Vec::new();
        let cfg = codeproof::mcp::McpConfig {
            allow_root: dir.path().to_path_buf(),
            read_only: true,
        };
        codeproof::mcp::serve_lines(line.as_bytes(), &mut out, &cfg).unwrap();
        serde_json::from_slice(&out).unwrap()
    };
    let r = mcp(
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{\"a\":1,\"a\":2}}\n",
    );
    assert_eq!(
        (&r["id"], &r["error"]["code"]),
        (&3.into(), &(-32600).into()),
        "{r}"
    );
    let r = mcp(
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{\"a\":{\"b\":1},\"b\":2}}\n",
    );
    assert!(r["result"]["tools"].is_array(), "{r}");
}

// An approval by "" or by a name that is shown backwards was signed.
// @req(CP-79)
#[test]
fn an_approval_names_somebody() {
    use codeproof::accept::evidence::unreadable_name;
    for name in [
        "",
        " ",
        "\t",
        "--",
        "\u{200b}",
        "bo\u{200b}ss",
        "\u{202e}ssob",
        "boss\u{2066}",
        "boss\n",
        "\u{a0}",
        "🚀",
        // A joiner or a form of a letter where there is none, and a flag that
        // is written with tags.
        "bo\u{200d}ss",
        "bo\u{200c}ss",
        "\u{645}\u{200c}",
        "\u{200d}\u{645}",
        "bo\u{fe0f}ss",
        // A script that has no such forms, and a selector of another kind.
        "Боб\u{fe0f}",
        "Боб\u{fe00}",
        "Zoë\u{e0100}",
        "神\u{fe0f}",
        "Bo ❤\u{fe00}",
        "Bo 1\u{e0100}",
        "Bo.\u{fe0f}",
        "bo \u{fe0f}",
        "神\u{fe00}\u{fe00}",
        "bo 🚀\u{200d}",
        "bo 🏴\u{e0067}\u{e007f}",
        "bo\u{2060}ss",
        "bo\u{feff}",
        "a\u{2028}b",
        "a\u{2029}b",
        "bo\u{fff9}x\u{fffb}",
    ] {
        assert!(unreadable_name(name).is_some(), "{name:?}");
    }
    let mark = unreadable_name("דוד\u{200f}").unwrap();
    assert!(
        mark.contains("U+200F") && mark.contains("character 4") && mark.contains("take it out"),
        "{mark}"
    );
    for name in [
        "boss",
        "Zoë O'Neil",
        "Zoe\u{308}",
        "李雷",
        "محمد",
        "नेहा",
        "release-team@corp",
        "7",
        // Persian, Hindi, Sinhala and Malayalam are written with joiners.
        "علی\u{200c}رضا کریمی",
        "शर्\u{200d}मा",
        "ශ්\u{200d}රී ලාල්",
        "അവന്\u{200d}",
        "ᠰᠠᠷᠠ\u{180e}ᠠ",
        "葛\u{e0100}城",
        "神\u{fe00}",
        "\u{1000}\u{fe00}\u{102f}",
        "\u{a840}\u{fe00}",
        "Bo ❤\u{fe0f}",
        "Bo 1\u{fe0f}\u{20e3}",
        "Bo 👩\u{200d}💻",
        "Bo 👩🏽\u{200d}💻",
        "Bo 🏳\u{fe0f}\u{200d}🌈",
    ] {
        assert_eq!(unreadable_name(name), None, "{name:?}");
    }
    // The command asks before it reads a file or a key.
    let run = |name: &str| {
        let dir = tempfile::tempdir().unwrap();
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["approve", "--policy", "none.toml", "--diff", "HEAD"])
            .args(["--sign-key", "none.pem", "--output", "a.json"])
            .args(["--approved-by", name])
            .current_dir(dir.path())
            .env("CODEPROOF_CACHE_DIR", dir.path().join("cache"))
            .output()
            .unwrap();
        assert!(!o.status.success());
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    assert!(
        run("\u{202e}ssob").contains("U+202E"),
        "{}",
        run("\u{202e}ssob")
    );
    assert!(!run("boss").contains("--approved-by"), "{}", run("boss"));
}
