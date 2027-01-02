//! 1.0.0-rc.15: a strict gate names the files that a test runner loads by
//! itself, where a change touches one and nothing protects it (CP-82).

use codeproof::accept::evidence::{AcceptanceReport, EvidenceIntegrity, Integrity};
use codeproof::accept::gate::{Decision, GateOptions, Outcome, decide};
use codeproof::accept::policy::Policy;
use serde_json::json;

const RULES: &str = "[[rules]]\nid = \"suite\"\nchecks = \"tests.suite\"\n";

fn gate(protect: &str, strict: bool, changed: &[&str]) -> Decision {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("p.toml");
    std::fs::write(&file, format!("[policy]\nname = \"p\"\n{RULES}{protect}")).unwrap();
    let policy = Policy::load(&file).unwrap();
    let report: AcceptanceReport = serde_json::from_value(json!({
        "schema_version": "1.0", "tool_version": "x",
        "generated_at": "2026-12-22T00:00:00Z", "verdict": "pass",
        "subject": {"kind": "software", "name": "pay"},
        "checks": [{"id": "tests.suite", "title": "suite", "kind": "observed", "verdict": "pass"}],
    }))
    .unwrap();
    let options = GateOptions {
        expected_policy_digest: Some(policy.digest.clone()),
        changed_paths: Some(changed.iter().map(|c| c.to_string()).collect()),
        changed_paths_from: Some("diff:main".into()),
        unbound: vec![None],
        evidence: vec![EvidenceIntegrity {
            path: "r.json".into(),
            digest: "x".into(),
            integrity: Integrity::Signed,
            key_id: Some("k".into()),
            key_verified: Some(true),
            uncommitted: false,
            note: None,
        }],
        strict,
        ..Default::default()
    };
    decide(&policy, std::slice::from_ref(&report), &options).unwrap()
}

// @req(CP-82)
#[test]
fn a_runner_file_that_nothing_protects_is_named() {
    let protects = |paths: &str| format!("[protect]\npaths = [{paths}]\n");
    for (case, protect, changed, named) in [
        ("none", String::new(), &["src/pay.py"][..], &[][..]),
        (
            "a new one",
            String::new(),
            &["src/pay.py", "tests/conftest.py"],
            &["tests/conftest.py"],
        ),
        (
            "one of another directory than the protected one",
            protects("\"conftest.py\""),
            &["tests/conftest.py"],
            &["tests/conftest.py"],
        ),
        (
            "in other letters",
            String::new(),
            &["Vite.Config.ts", "NuGet.Config"],
            &["Vite.Config.ts", "NuGet.Config"],
        ),
        (
            "what a build compiles and runs first",
            String::new(),
            &["buildSrc/src/main/java/Early.java", "go.work"],
            &["buildSrc/src/main/java/Early.java", "go.work"],
        ),
        (
            "a name that only looks like one",
            String::new(),
            &["docs/conftest.py.md", "src/my_build.rs", "go.sum"],
            &[],
        ),
    ] {
        let made = gate(&protect, true, changed);
        let mut said = made.warnings.iter();
        let said = said.find(|w| w.contains("loads by itself"));
        assert_eq!(said.is_some(), !named.is_empty(), "{case}: {said:?}");
        for name in named {
            assert!(said.unwrap().contains(name), "{case}: {said:?}");
        }
        for name in changed.iter().filter(|c| !named.contains(c)) {
            assert!(!said.is_some_and(|s| s.contains(name)), "{case}: {said:?}");
        }
        // It asks for a review and refuses nothing.
        assert_eq!(made.outcome, Outcome::Accept, "{case}: {:?}", made.reasons);
    }
    // Protected, it needs an approval, and that is said instead.
    let made = gate(
        &protects("\"**/conftest.py\""),
        true,
        &["tests/conftest.py"],
    );
    assert_eq!(made.outcome, Outcome::Block);
    assert!(!made.warnings.iter().any(|w| w.contains("loads by itself")));
    // The default gate does not ask what protects such a file.
    let made = gate("", false, &["tests/conftest.py"]);
    assert!(!made.warnings.iter().any(|w| w.contains("loads by itself")));
}
