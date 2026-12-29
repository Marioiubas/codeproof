//! Conservative intraprocedural data-flow analysis over test bodies.
//!
//! Each language lives in its own module; this module holds the shared
//! value-origin lattice and re-exports the per-language entry points.

use crate::analyzer::{ScannedFile, make_finding, node_text};
use crate::language::Language;
use crate::model::{Confidence, FileAnalysis, FindingKind, Severity};
use crate::walk::Visit;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

pub mod assertion;
mod changed;
mod csharp;
pub(crate) mod defs;
mod given_back;
mod go;
pub(crate) mod go_tables;
pub mod helpers;
mod java;
mod java_mocks;
pub mod js_names;
mod js_stand_ins;
mod kotlin;
pub mod library_types;
pub(crate) mod nearest;
mod outcome;
pub mod owners;
mod plain;
pub(crate) mod py_base_tests;
mod py_filled;
pub mod py_names;
mod py_stand_ins;
mod python;
pub(crate) mod references;
mod ruby;
mod rust;
pub mod shapes;
pub(crate) mod shared;
mod stand_in;
mod ts;
mod unclear;
mod waited;

pub(crate) use changed::GoFile;
pub use csharp::*;
pub use go::*;
pub use java::*;
pub use kotlin::*;
pub use python::*;
pub use ruby::*;
pub use rust::*;
pub use ts::*;

/// How deep the data-flow evaluators and statement walks of one test may
/// recurse.
///
/// Every walk over a syntax tree in this module is either iterative (the
/// collectors: identifiers, escaped and written locals, assertions, tests)
/// or bounded by this depth, so the depth of a file's syntax tree costs
/// heap, never call stack. The evaluators fold operator chains, brackets
/// and member accesses on an explicit work list (see [`eval_joined`]);
/// what still recurses — a statement nested in a statement, a receiver
/// whose value is transformed rather than passed through
/// (`x.to_string()`), a nested matcher — counts against this bound.
///
/// Real tests nest a few levels. A test that goes past the bound is not
/// judged: [`Budget::exceeded`] is set, and the test's caller reports
/// nothing for it. Abstaining only ever removes findings: an evaluator
/// past the bound returns [`ValueOrigin::Unknown`], and the whole test is
/// then dropped, so no partial result (an assertion not recorded, a
/// write not seen, a mock join) can ever make a finding appear.
pub(crate) const MAX_EVAL_DEPTH: usize = 200;

/// Things placed in a file (stubs, by position) and the test bodies:
/// which apply to a given test, those outside every test body and those
/// inside its own, found without looking at every thing for every test.
pub(super) struct Placed {
    /// Indices of the things outside every test body, in order.
    outside: Vec<usize>,
    /// (position, index) of every thing, by position.
    by_pos: Vec<(usize, usize)>,
}

impl Placed {
    pub(super) fn new(positions: &[usize], bodies: &[std::ops::Range<usize>]) -> Self {
        // The union of the bodies, as disjoint sorted ranges.
        let mut sorted: Vec<std::ops::Range<usize>> =
            bodies.iter().filter(|r| !r.is_empty()).cloned().collect();
        sorted.sort_by_key(|r| r.start);
        let mut union: Vec<std::ops::Range<usize>> = Vec::new();
        for r in sorted {
            match union.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => union.push(r),
            }
        }
        let in_some_body = |pos: usize| {
            let i = union.partition_point(|r| r.end <= pos);
            union.get(i).is_some_and(|r| r.contains(&pos))
        };
        let outside = (0..positions.len())
            .filter(|&i| !in_some_body(positions[i]))
            .collect();
        let mut by_pos: Vec<(usize, usize)> = positions
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        by_pos.sort_unstable();
        Placed { outside, by_pos }
    }

    /// Indices of the things that apply to a test whose body is `body`:
    /// those outside every test body, then those inside `body`.
    pub(super) fn applying(
        &self,
        body: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> + '_ {
        let from = self.by_pos.partition_point(|&(p, _)| p < body.start);
        let to = self.by_pos.partition_point(|&(p, _)| p < body.end);
        self.outside
            .iter()
            .copied()
            .chain(self.by_pos[from..to.max(from)].iter().map(|&(_, i)| i))
    }
}

/// The recursion depth of one test's evaluators and statement walks
/// (see [`MAX_EVAL_DEPTH`]). Interior mutability: the evaluators take the
/// test state by shared reference.
#[derive(Debug, Default)]
pub(super) struct Budget {
    depth: std::cell::Cell<usize>,
    exceeded: std::cell::Cell<bool>,
}

impl Budget {
    /// Enters one level. False, and the budget is marked exceeded, when
    /// the bound is reached: the caller then abstains without recursing.
    /// Every `true` must be matched by one [`Budget::leave`].
    pub(super) fn enter(&self) -> bool {
        let d = self.depth.get();
        if d >= MAX_EVAL_DEPTH {
            self.exceeded.set(true);
            return false;
        }
        self.depth.set(d + 1);
        true
    }

    /// Leaves the level [`Budget::enter`] entered.
    pub(super) fn leave(&self) {
        self.depth.set(self.depth.get().saturating_sub(1));
    }

    /// Marks the test as not analysable (see [`MAX_EVAL_DEPTH`]).
    pub(super) fn abstain(&self) {
        self.exceeded.set(true);
    }

    /// True when some walk of the test went past the bound: the test must
    /// be reported as having no findings.
    pub(super) fn exceeded(&self) -> bool {
        self.exceeded.get()
    }
}

/// Evaluates `root` without recursing on the syntax tree: the value of a
/// node is the join of what `step` returns for it and the values of the
/// nodes `step` pushes onto the work list. An operator, a bracket or a
/// member access whose value is the join of its operands pushes them and
/// returns [`ValueOrigin::LocalPure`] (the identity of both joins); a
/// leaf returns its value. Both joins are commutative, associative and
/// idempotent, so the order the work list is drained in does not matter.
///
/// `step` may still call the evaluator for an operand whose value it
/// transforms rather than joins; each such call enters `budget` once, and
/// past the bound the evaluation is [`ValueOrigin::Unknown`] and the test
/// abstains (see [`MAX_EVAL_DEPTH`]).
pub(super) fn eval_joined<'t>(
    budget: &Budget,
    root: Node<'t>,
    join: fn(ValueOrigin, ValueOrigin) -> ValueOrigin,
    mut step: impl FnMut(Node<'t>, &mut Vec<Node<'t>>) -> ValueOrigin,
) -> ValueOrigin {
    if !budget.enter() {
        return ValueOrigin::Unknown;
    }
    let mut out = ValueOrigin::LocalPure;
    let mut work = vec![root];
    while let Some(n) = work.pop() {
        out = join(out, step(n, &mut work));
    }
    budget.leave();
    out
}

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
    pub(crate) fn join(self, other: Self) -> Self {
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

/// The same question for the languages whose rules read the syntax first:
/// the rules counted more assertions in the test around `body` than the
/// flow recorded, so one of them is in a form the flow does not follow (an
/// imported helper, `block_on(async { .. })`, `sinon.assert.*`). One that
/// only a thrown exception reaches (`catch (e) { fail(e); }`), in a Rust
/// closure under a name, which the flow does follow, or in a closure that
/// sees nothing but constants, is no such form.
fn counted_more_than_seen(
    out: &FileAnalysis,
    name: &str,
    body: Node<'_>,
    source: &str,
    recorded: usize,
) -> bool {
    let mut elsewhere = 0;
    let mut computed = None;
    crate::walk::preorder(body, |n, _| {
        let set_apart = match n.kind() {
            "arrow_function"
            | "function_expression"
            | "func_literal"
            | "lambda_expression"
            | "closure_expression"
            | "async_block"
                if n.id() != body.id() =>
            {
                let computed = computed.get_or_insert_with(|| computed_names(body, source));
                sees_only_constants(n, source, computed)
            }
            "catch_clause" | "except_clause" | "rescue" | "catch_block" => true,
            "let_declaration" => n
                .child_by_field_name("value")
                .is_some_and(|v| v.kind() == "closure_expression"),
            _ => false,
        };
        if !set_apart {
            return crate::walk::Visit::Descend;
        }
        let text = source.get(n.byte_range()).unwrap_or_default();
        elsewhere += [
            "assert", "Assert", "expect", "fail(", ".Error(", ".Errorf(", ".Fatal(", ".Fatalf(",
        ]
        .iter()
        .map(|w| text.match_indices(w).count())
        .sum::<usize>();
        crate::walk::Visit::Skip
    });
    let (first, last) = (body.start_position().row + 1, body.end_position().row + 1);
    out.tests
        .iter()
        .filter(|t| t.name == name && t.line <= first && last <= t.end_line)
        .min_by_key(|t| t.end_line - t.line)
        .is_some_and(|t| t.assertions > recorded + elsewhere)
}

fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty())
        .map(move |w| (w.as_ptr() as usize - text.as_ptr() as usize + w.len(), w))
}

/// The variables of a test that a call gave their value.
fn computed_names<'s>(body: Node<'_>, source: &'s str) -> BTreeSet<&'s str> {
    let mut names = BTreeSet::new();
    crate::walk::preorder(body, |n, _| {
        if matches!(
            n.kind(),
            "variable_declarator"
                | "short_var_declaration"
                | "var_spec"
                | "let_declaration"
                | "assignment_expression"
                | "assignment_statement"
        ) && let Some((name, value)) = source.get(n.byte_range()).and_then(|t| t.split_once('='))
            && value.contains('(')
        {
            names.extend(words(name).map(|(_, w)| w));
        }
        crate::walk::Visit::Descend
    });
    names
}

/// `t.Run("x", func(t *testing.T) { if 3 != 3 { t.Fatal() } })`: a closure
/// that calls nothing but assertions, reads no variable that a call gave its
/// value, and is given nothing that one made.
fn sees_only_constants(closure: Node<'_>, source: &str, computed: &BTreeSet<&str>) -> bool {
    const SAYS: &[&str] = &[
        "to", "be", "not", "error", "fatal", "is", "equal", "fail", "for", "of", "aslist", "run",
        "if", "while", "some", "ok", "async", "return", "it", "func", "function", "list", "print",
        "log",
    ];
    // Exactly these: `assertSum(1, 2)` is the project's, and may call it.
    const CHECKS: &[&str] = &[
        "assert",
        "expect",
        "assertall",
        "assertequals",
        "assertequal",
        "asserttrue",
        "assertfalse",
        "assertnull",
        "assertnotnull",
        "assertthat",
        "assertnotequals",
        "assertsame",
        "assertarrayequals",
        "assert_eq",
        "assert_ne",
        "assert_matches",
        "debug_assert",
        "debug_assert_eq",
    ];
    let calls_others = |text: &str| {
        words(text).any(|(end, w)| {
            let called = text[end..].trim_start_matches('!').starts_with('(');
            let lower = w.to_ascii_lowercase();
            called
                && !CHECKS.contains(&lower.as_str())
                && !SAYS.iter().any(|s| lower.starts_with(s))
        })
    };
    let text = source.get(closure.byte_range()).unwrap_or_default();
    if calls_others(text) || words(text).any(|(_, w)| computed.contains(w)) {
        return false;
    }
    // What the statement says before it: `add(1, 2).forEach(`.
    let before = source.get(..closure.start_byte()).unwrap_or_default();
    let before = before.rsplit(['\n', ';', '{']).next().unwrap_or_default();
    let given = closure
        .child_by_field_name("parameters")
        .or_else(|| closure.child_by_field_name("parameter"))
        .is_some_and(|p| {
            words(source.get(p.byte_range()).unwrap_or_default())
                .next()
                .is_some()
        });
    closure.kind() == "func_literal"
        || !given
        || !(calls_others(before) || words(before).any(|(_, w)| computed.contains(w)))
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
                if assertion::is_constant(family, rec.text) {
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
        let asks = |r: &&AssertionRecord<'_>| {
            family == assertion::Family::Kotlin && kotlin::asks_a_mock(r.text)
        };
        let what = if mocked.iter().all(asks) {
            "calls a mock of its own and asserts only how that was called"
        } else {
            "stubs a mock and asserts only the values the mock returns"
        };
        let mut finding = make_finding(
            FindingKind::CriticalBehaviorHiddenBehindMocks,
            Severity::High,
            file,
            first.node,
            test_name,
            format!(
                "{language} test `{test_name}` {what}, without evidence from unmocked production code"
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
from app import billing

@patch("app.billing.charge_card")
def test_mocked(mock_charge):
    res = billing.charge_card(100)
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
