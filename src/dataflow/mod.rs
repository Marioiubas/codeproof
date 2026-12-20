//! Conservative intraprocedural data-flow analysis over test bodies.
//!
//! Each language lives in its own module; this module holds the shared
//! value-origin lattice and re-exports the per-language entry points.

use crate::analyzer::{ScannedFile, make_finding, node_text};
use crate::language::Language;
use crate::model::{Confidence, FileAnalysis, FindingKind, Severity};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

pub mod assertion;
mod csharp;
mod go;
pub mod helpers;
mod java;
mod kotlin;
mod python;
mod ruby;
mod rust;
mod ts;

pub use csharp::*;
pub use go::*;
pub use java::*;
pub use kotlin::*;
pub use python::*;
pub use ruby::*;
pub use rust::*;
pub use ts::*;

/// Provenance of a value inside a test block across TS/JS, Rust, and Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueOrigin {
    /// Derived from calling/referencing a real production symbol.
    ProductionDerived,
    /// Derived from a mocked/patched production symbol or module (`vi.mock`, `jest.mock`, `@patch`).
    MockedProduction,
    /// Provably derived only from literals, pure local constants, or pure operations on them.
    LocalPure,
    /// Unknown or dynamic provenance (unresolved helpers, side-effect callbacks, branches).
    Unknown,
}

impl ValueOrigin {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::ProductionDerived, _) | (_, Self::ProductionDerived) => Self::ProductionDerived,
            (Self::MockedProduction, _) | (_, Self::MockedProduction) => Self::MockedProduction,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::LocalPure, Self::LocalPure) => Self::LocalPure,
        }
    }
}

/// A test found by the Kotlin, C# or Ruby analyzer that runs: its name,
/// the node its findings point at, and the code it runs.
pub struct DfTest<'t> {
    pub name: String,
    pub node: Node<'t>,
    pub body: Node<'t>,
    /// The framework checks the test outside its body: JUnit 4
    /// `@Test(expected = …)`, MSTest `[ExpectedException]`, an RSpec
    /// `before` hook that sets a message expectation.
    pub checked_outside: bool,
}

/// The join of the Kotlin, C# and Ruby data flow. Unlike
/// [`ValueOrigin::join`], an unknown part makes a mocked value unknown: a
/// value is "only mocked" when every part of it is known to be mocked or
/// a constant, so CP013 never fires on a value that may come from the
/// code under test.
fn join_strict(a: ValueOrigin, b: ValueOrigin) -> ValueOrigin {
    use ValueOrigin::*;
    match (a, b) {
        (ProductionDerived, _) | (_, ProductionDerived) => ProductionDerived,
        (Unknown, _) | (_, Unknown) => Unknown,
        (MockedProduction, _) | (_, MockedProduction) => MockedProduction,
        (LocalPure, LocalPure) => LocalPure,
    }
}

/// What the data flow of one Kotlin, C# or Ruby test found.
#[derive(Default)]
struct Flow<'a> {
    assertions: Vec<AssertionRecord<'a>>,
    /// Statements discarding a production call's result: (statement,
    /// callee as written, identifiers of the call).
    ignored: Vec<(Node<'a>, String, Vec<String>)>,
    asserted_identifiers: BTreeSet<String>,
}

/// True when `body` holds an assertion (by `is_assertion`) outside every
/// assertion the flow recorded: in a lambda passed to code the flow does
/// not follow, a local function, an initialiser. What it checks is
/// unknown, so it counts as a non-constant assertion.
fn has_unseen_assertion(
    body: Node<'_>,
    flow: &Flow<'_>,
    is_assertion: &dyn Fn(Node<'_>) -> bool,
) -> bool {
    crate::analyzer::common::descendants(body)
        .into_iter()
        .any(|d| {
            is_assertion(d)
                && !flow.assertions.iter().any(|r| {
                    r.node.start_byte() <= d.start_byte() && d.end_byte() <= r.node.end_byte()
                })
        })
}

/// Reports CP009, CP012 and CP013 for one Kotlin, C# or Ruby test, by the
/// rules the other languages use:
///
/// - CP009 for each non-tautological assertion whose every operand is a
///   local constant or literal;
/// - CP013 when at least one assertion checks a value returned by a stubbed
///   mock and no assertion checks anything else (production-derived or
///   unknown);
/// - CP012 for each discarded production call when no assertion checks a
///   value that is not a local constant.
fn report_flow(
    flow: &Flow<'_>,
    language: &str,
    family: assertion::Family,
    file: &str,
    test_name: &str,
    source: &str,
    out: &mut FileAnalysis,
) {
    let mut emitted_disconnected = false;
    let mut has_non_pure = false;
    let mut has_other = false;
    let mut mocked = Vec::new();
    for rec in &flow.assertions {
        match rec.origin {
            ValueOrigin::LocalPure => {
                if assertion::is_tautological(family, rec.text) {
                    continue;
                }
                emitted_disconnected = true;
                let mut finding = make_finding(
                    FindingKind::DisconnectedAssertion,
                    Severity::High,
                    file,
                    rec.node,
                    test_name,
                    format!(
                        "{language} assertion `{}` in `{test_name}` checks only local constants/literals with no data-flow dependency on production code",
                        rec.text.lines().next().unwrap_or("").trim()
                    ),
                    source,
                );
                finding.confidence = Confidence::High;
                out.findings.push(finding);
            }
            ValueOrigin::MockedProduction => {
                has_non_pure = true;
                mocked.push(rec);
            }
            ValueOrigin::ProductionDerived | ValueOrigin::Unknown => {
                has_non_pure = true;
                has_other = true;
            }
        }
    }
    if !has_other && let Some(first) = mocked.first() {
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first.node,
            test_name,
            format!(
                "{language} test `{test_name}` stubs a mock and asserts only the values the mock returns, without evidence from unmocked production code"
            ),
            source,
        );
        finding.confidence = Confidence::High;
        out.findings.push(finding);
    }
    if has_non_pure {
        return;
    }
    for (stmt, sym, captures) in &flow.ignored {
        if captures
            .iter()
            .any(|id| flow.asserted_identifiers.contains(id))
        {
            continue;
        }
        let mut finding = make_finding(
            FindingKind::IgnoredProductionReturn,
            Severity::Medium,
            file,
            *stmt,
            sym,
            format!(
                "{language} test `{test_name}` invokes `{sym}` but discards its return value without asserting production-derived state"
            ),
            source,
        );
        finding.confidence = if emitted_disconnected || flow.assertions.is_empty() {
            Confidence::High
        } else {
            Confidence::Medium
        };
        out.findings.push(finding);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::analyze_source;
    use crate::language::Language;

    #[test]
    fn detects_test_a_disconnected_assertion_cp009() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", () => {
    const a = 2 + 2;
    expect(a).toBe(4);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );
    }

    #[test]
    fn detects_test_b_ignored_production_return_cp012() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", () => {
    verifyToken("expired");
    expect(2 + 2).toBe(4);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );
    }

    #[test]
    fn accepts_test_c_behavioral_assertion_and_destructuring_async() {
        let src = r#"
import { verifyToken } from "../src/auth";

test("rejects expired tokens", async () => {
    const { valid, error } = await verifyToken("expired");
    expect(valid).toBe(false);
    expect(error).toBe("TOKEN_EXPIRED");
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn accepts_throw_and_rejects_and_side_effect_callbacks() {
        let src = r#"
import { verifyToken, registerHook, emitLogin } from "../src/auth";

test("rejects via promise rejection", async () => {
    await expect(verifyToken("bad")).rejects.toThrow("expired");
});

test("records side effect via callback", () => {
    const events: string[] = [];
    registerHook((ev: string) => events.push(ev));
    emitLogin("alice");
    expect(events.length).toBe(1);
});
"#;
        let analysis = analyze_source("tests/auth.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn abstains_on_unknown_local_helper_without_false_positive() {
        let src = r#"
function buildFixture() {
    return { status: 200 };
}

test("checks fixture status", () => {
    const res = buildFixture();
    expect(res.status).toBe(200);
});
"#;
        let analysis = analyze_source("tests/helper.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis.findings.is_empty(),
            "unexpected findings: {:?}",
            analysis.findings
        );
    }

    #[test]
    fn detects_ts_mocked_behavior_cp013() {
        let src = r#"
import { chargeCard } from "../src/billing";
vi.mock("../src/billing");
test("charges card only via mock", () => {
    const res = chargeCard(100);
    expect(res).toBe(true);
});
"#;
        let analysis = analyze_source("tests/billing.test.ts", Language::TypeScript, src).unwrap();
        assert!(
            analysis
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
        );
    }

    #[test]
    fn analyzes_rust_cp009_cp012_and_clean_mut_tests() {
        let bad_a = r#"
use crate::auth::verify_token;
#[test]
fn test_a() {
    let sum = 2 + 2;
    assert_eq!(sum, 4);
}
"#;
        let a = analyze_source("tests/a_test.rs", Language::Rust, bad_a).unwrap();
        assert!(
            a.findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );

        let bad_b = r#"
use crate::auth::verify_token;
#[test]
fn test_b() {
    verify_token("expired");
    assert_eq!(2 + 2, 4);
}
"#;
        let b = analyze_source("tests/b_test.rs", Language::Rust, bad_b).unwrap();
        assert!(
            b.findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );

        let clean = r#"
use crate::auth::verify_token;
#[test]
fn test_c() {
    let mut items = vec![];
    items.push(verify_token("ok"));
    assert_eq!(items.len(), 1);
}
"#;
        let c = analyze_source("tests/c_test.rs", Language::Rust, clean).unwrap();
        assert!(
            c.findings.is_empty(),
            "unexpected findings: {:?}",
            c.findings
        );
    }

    #[test]
    fn analyzes_python_cp009_cp012_cp013_and_clean_tests() {
        let bad_a = r#"
from app.auth import verify_token

def test_a():
    expected = 2 + 2
    assert expected == 4
"#;
        let a = analyze_source("tests/test_a.py", Language::Python, bad_a).unwrap();
        assert!(
            a.findings
                .iter()
                .any(|f| f.kind == FindingKind::DisconnectedAssertion)
        );

        let bad_b = r#"
from app.auth import verify_token

def test_b():
    verify_token("expired")
    assert 2 + 2 == 4
"#;
        let b = analyze_source("tests/test_b.py", Language::Python, bad_b).unwrap();
        assert!(
            b.findings
                .iter()
                .any(|f| f.kind == FindingKind::IgnoredProductionReturn)
        );

        let bad_mock = r#"
from unittest.mock import patch
from app.billing import charge_card

@patch("app.billing.charge_card")
def test_mocked(mock_charge):
    res = charge_card(100)
    assert res == True
"#;
        let m = analyze_source("tests/test_mock.py", Language::Python, bad_mock).unwrap();
        assert!(
            m.findings
                .iter()
                .any(|f| f.kind == FindingKind::CriticalBehaviorHiddenBehindMocks)
        );

        let clean = r#"
from app.auth import verify_token

def test_c():
    res = verify_token("expired")
    assert res["valid"] is False
"#;
        let c = analyze_source("tests/test_c.py", Language::Python, clean).unwrap();
        assert!(
            c.findings.is_empty(),
            "unexpected findings: {:?}",
            c.findings
        );
    }
}
