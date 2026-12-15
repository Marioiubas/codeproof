use crate::language::Language;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Severity of an integrity or test-quality finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Medium => "MEDIUM",
            Self::Low => "LOW",
        }
    }
}

/// Detector confidence for static, data-flow, or runtime findings.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    #[default]
    High,
    Medium,
    Low,
}

impl Confidence {
    pub fn label(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

/// Classification of static, data-flow, or behavioral integrity issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    PlaceholderImpl,
    SkippedTest,
    AssertionlessTest,
    TautologicalAssertion,
    SwallowedError,
    MockedProduction,
    HardcodedSecret,
    ExcessiveMocking,
    DisconnectedAssertion,
    RequirementCodeNeverExecuted,
    CriticalBranchNotExercised,
    IgnoredProductionReturn,
    CriticalBehaviorHiddenBehindMocks,
    StaleRequirementEvidence,
    WeakOracle,
    FocusedTest,
    UnawaitedAssertion,
}

impl FindingKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => "Placeholder Implementation",
            Self::SkippedTest => "Skipped Test",
            Self::AssertionlessTest => "Assertionless Test",
            Self::TautologicalAssertion => "Tautological Assertion",
            Self::SwallowedError => "Swallowed Error",
            Self::MockedProduction => "Mocked Production Logic",
            Self::HardcodedSecret => "Hardcoded Secret",
            Self::ExcessiveMocking => "Excessive Mocking",
            Self::DisconnectedAssertion => "Disconnected Assertion",
            Self::RequirementCodeNeverExecuted => "Requirement Code Never Executed",
            Self::CriticalBranchNotExercised => "Critical Branch Not Exercised",
            Self::IgnoredProductionReturn => "Ignored Production Return",
            Self::CriticalBehaviorHiddenBehindMocks => "Critical Behavior Hidden Behind Mocks",
            Self::StaleRequirementEvidence => "Stale Requirement Evidence",
            Self::WeakOracle => "Weak Oracle",
            Self::FocusedTest => "Focused Test",
            Self::UnawaitedAssertion => "Unawaited Assertion",
        }
    }

    pub fn rule_id(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => "CP001",
            Self::SkippedTest => "CP002",
            Self::AssertionlessTest => "CP003",
            Self::TautologicalAssertion => "CP004",
            Self::SwallowedError => "CP005",
            Self::MockedProduction => "CP006",
            Self::HardcodedSecret => "CP007",
            Self::ExcessiveMocking => "CP008",
            Self::DisconnectedAssertion => "CP009",
            Self::RequirementCodeNeverExecuted => "CP010",
            Self::CriticalBranchNotExercised => "CP011",
            Self::IgnoredProductionReturn => "CP012",
            Self::CriticalBehaviorHiddenBehindMocks => "CP013",
            Self::StaleRequirementEvidence => "CP014",
            Self::WeakOracle => "CP015",
            Self::FocusedTest => "CP016",
            Self::UnawaitedAssertion => "CP017",
        }
    }

    pub fn slug(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => "placeholder_impl",
            Self::SkippedTest => "skipped_test",
            Self::AssertionlessTest => "assertionless_test",
            Self::TautologicalAssertion => "tautological_assertion",
            Self::SwallowedError => "swallowed_error",
            Self::MockedProduction => "mocked_production",
            Self::HardcodedSecret => "hardcoded_secret",
            Self::ExcessiveMocking => "excessive_mocking",
            Self::DisconnectedAssertion => "disconnected_assertion",
            Self::RequirementCodeNeverExecuted => "requirement_code_never_executed",
            Self::CriticalBranchNotExercised => "critical_branch_not_exercised",
            Self::IgnoredProductionReturn => "ignored_production_return",
            Self::CriticalBehaviorHiddenBehindMocks => "critical_behavior_hidden_behind_mocks",
            Self::StaleRequirementEvidence => "stale_requirement_evidence",
            Self::WeakOracle => "weak_oracle",
            Self::FocusedTest => "focused_test",
            Self::UnawaitedAssertion => "unawaited_assertion",
        }
    }

    pub fn remediation(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => {
                "Replace placeholder stubs or empty bodies with full production logic."
            }
            Self::SkippedTest => {
                "Re-enable the skipped test and fix the underlying flakiness or assertion."
            }
            Self::AssertionlessTest => {
                "Add meaningful behavioral assertions verifying observable outputs or errors."
            }
            Self::TautologicalAssertion => {
                "Replace tautological assertions with assertions comparing computed outputs to expected values."
            }
            Self::SwallowedError => {
                "Propagate, return, or handle the error instead of silently discarding it."
            }
            Self::MockedProduction => {
                "Remove mock/fake/stub helper logic from production source modules."
            }
            Self::HardcodedSecret => {
                "Remove the embedded credential and load it from environment variables or a secret manager."
            }
            Self::ExcessiveMocking => {
                "Reduce mock stubbing and assert real behavior with fewer mocked collaborators."
            }
            Self::DisconnectedAssertion => {
                "Assert values derived from calling production symbols rather than pure local constants or literals."
            }
            Self::RequirementCodeNeverExecuted => {
                "Ensure requirement-mapped tests execute the mapped production source files at runtime."
            }
            Self::CriticalBranchNotExercised => {
                "Add test cases exercising uncovered conditional branches in requirement-mapped files."
            }
            Self::IgnoredProductionReturn => {
                "Bind the production call result and assert on its returned value or thrown error."
            }
            Self::CriticalBehaviorHiddenBehindMocks => {
                "Test real production logic or an isolated in-memory boundary rather than asserting mocked return values of the module under test."
            }
            Self::StaleRequirementEvidence => {
                "Re-run tests and runtime coverage covering the changed production files/lines mapped to this requirement."
            }
            Self::WeakOracle => {
                "Assert on the value itself (equality, error kind, state change), not only that it exists or succeeded."
            }
            Self::FocusedTest => {
                "Remove `.only`/`fit`/`fdescribe` so every test in the file runs again."
            }
            Self::UnawaitedAssertion => {
                "`await` or `return` the `.resolves`/`.rejects` assertion so the test waits for it."
            }
        }
    }

    pub fn all() -> &'static [FindingKind] {
        &[
            Self::PlaceholderImpl,
            Self::SkippedTest,
            Self::AssertionlessTest,
            Self::TautologicalAssertion,
            Self::SwallowedError,
            Self::MockedProduction,
            Self::HardcodedSecret,
            Self::ExcessiveMocking,
            Self::DisconnectedAssertion,
            Self::RequirementCodeNeverExecuted,
            Self::CriticalBranchNotExercised,
            Self::IgnoredProductionReturn,
            Self::CriticalBehaviorHiddenBehindMocks,
            Self::StaleRequirementEvidence,
            Self::WeakOracle,
            Self::FocusedTest,
            Self::UnawaitedAssertion,
        ]
    }

    pub fn default_severity(&self) -> Severity {
        match self {
            Self::PlaceholderImpl | Self::HardcodedSecret => Severity::Critical,
            Self::SkippedTest
            | Self::AssertionlessTest
            | Self::TautologicalAssertion
            | Self::MockedProduction
            | Self::DisconnectedAssertion
            | Self::RequirementCodeNeverExecuted
            | Self::CriticalBehaviorHiddenBehindMocks
            | Self::StaleRequirementEvidence
            | Self::FocusedTest => Severity::High,
            Self::SwallowedError
            | Self::ExcessiveMocking
            | Self::CriticalBranchNotExercised
            | Self::IgnoredProductionReturn
            | Self::WeakOracle
            | Self::UnawaitedAssertion => Severity::Medium,
        }
    }

    pub fn example_bad(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => {
                "fn charge(cents: u64) -> bool {\n    todo!(\"implement billing\")\n}"
            }
            Self::SkippedTest => "#[test]\n#[ignore]\nfn test_tenant_isolation() { ... }",
            Self::AssertionlessTest => "#[test]\nfn test_smoke() {\n    let _ = compute(42);\n}",
            Self::TautologicalAssertion => "#[test]\nfn test_valid() {\n    assert!(true);\n}",
            Self::SwallowedError => "match save_order() {\n    Ok(_) => {}\n    Err(_) => {}\n}",
            Self::MockedProduction => "pub fn stub_payment_gateway() -> bool { true }",
            Self::HardcodedSecret => "const KEY: &str = \"sk_...redacted...\";",
            Self::ExcessiveMocking => {
                "test(\"flow\", () => {\n  jest.mock(\"./db\");\n  jest.fn().mockReturnValue(true);\n});"
            }
            Self::DisconnectedAssertion => {
                "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const x = 2 + 2;\n  expect(x).toBe(4);\n});"
            }
            Self::RequirementCodeNeverExecuted => {
                "/* Mapped file src/expiry.ts has 0 executed lines in runtime coverage */"
            }
            Self::CriticalBranchNotExercised => {
                "/* Mapped file src/auth.ts has branch coverage below threshold */"
            }
            Self::IgnoredProductionReturn => {
                "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  verifyToken(expiredToken);\n  expect(1 + 1).toBe(2);\n});"
            }
            Self::CriticalBehaviorHiddenBehindMocks => {
                "import { chargeCard } from \"./billing\";\nvi.mock(\"./billing\");\ntest(\"charges\", () => {\n  expect(chargeCard(100)).toBe(true);\n});"
            }
            Self::StaleRequirementEvidence => {
                "/* Production file src/auth.ts changed relative to HEAD while runtime tests were skipped or changed lines had 0 coverage */"
            }
            Self::WeakOracle => {
                "#[test]\nfn parses_token() {\n    assert!(parse(\"a.b.c\").is_ok());\n}"
            }
            Self::FocusedTest => {
                "it.only(\"charges the card\", () => {\n  expect(charge(100).ok).toBe(true);\n});\nit(\"refunds\", () => { /* never runs */ });"
            }
            Self::UnawaitedAssertion => {
                "it(\"loads\", () => {\n  expect(load(\"a\")).resolves.toEqual({ id: \"a\" });\n});"
            }
        }
    }

    pub fn example_good(&self) -> &'static str {
        match self {
            Self::PlaceholderImpl => {
                "fn charge(cents: u64) -> bool {\n    cents > 0 && submit_payment(cents).is_ok()\n}"
            }
            Self::SkippedTest => {
                "#[test]\nfn test_tenant_isolation() {\n    assert!(!can_read(\"tenant-a\", \"tenant-b\"));\n}"
            }
            Self::AssertionlessTest => {
                "#[test]\nfn test_smoke() {\n    assert_eq!(compute(42), 84);\n}"
            }
            Self::TautologicalAssertion => {
                "#[test]\nfn test_valid() {\n    assert!(!is_session_valid(200, 100));\n}"
            }
            Self::SwallowedError => "save_order().map_err(|e| log_and_propagate(e))?;",
            Self::MockedProduction => {
                "pub fn charge_gateway(client: &impl Gateway) -> Result<(), Error> { client.charge() }"
            }
            Self::HardcodedSecret => "let key = std::env::var(\"API_KEY\")?;",
            Self::ExcessiveMocking => {
                "test(\"flow\", () => {\n  const out = runFlow(inMemoryRepo());\n  expect(out.status).toBe(\"paid\");\n});"
            }
            Self::DisconnectedAssertion => {
                "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const res = verifyToken(expiredToken);\n  expect(res.valid).toBe(false);\n});"
            }
            Self::RequirementCodeNeverExecuted => {
                "/* Run runtime coverage tests that exercise every mapped requirement file */"
            }
            Self::CriticalBranchNotExercised => {
                "/* Add positive and negative branch tests exercising error and boundary paths */"
            }
            Self::IgnoredProductionReturn => {
                "import { verifyToken } from \"./auth\";\ntest(\"rejects expired\", () => {\n  const res = verifyToken(expiredToken);\n  expect(res.error).toBe(\"TOKEN_EXPIRED\");\n});"
            }
            Self::CriticalBehaviorHiddenBehindMocks => {
                "import { chargeCard } from \"./billing\";\ntest(\"charges\", () => {\n  const res = chargeCard(100, fakeGateway);\n  expect(res.settled).toBe(true);\n});"
            }
            Self::StaleRequirementEvidence => {
                "/* Run `codeproof verify --diff HEAD --collect-coverage` and ensure changed lines are executed by passing tests */"
            }
            Self::WeakOracle => {
                "#[test]\nfn parses_token() {\n    assert_eq!(parse(\"a.b.c\").unwrap().subject, \"b\");\n}"
            }
            Self::FocusedTest => {
                "it(\"charges the card\", () => {\n  expect(charge(100).ok).toBe(true);\n});\nit(\"refunds\", () => { /* runs */ });"
            }
            Self::UnawaitedAssertion => {
                "it(\"loads\", async () => {\n  await expect(load(\"a\")).resolves.toEqual({ id: \"a\" });\n});"
            }
        }
    }
}

/// A concrete integrity or test-quality issue anchored to an exact AST, data-flow, or runtime span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub severity: Severity,
    #[serde(default)]
    pub confidence: Confidence,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub symbol: String,
    pub message: String,
    pub snippet: String,
}

/// A discovered test case and its requirement tags / assertion metrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCase {
    pub name: String,
    pub file: String,
    pub line: usize,
    #[serde(default)]
    pub end_line: usize,
    pub assertions: usize,
    pub skipped: bool,
    pub requirement_ids: Vec<String>,
    /// How the test was declared. Only non-`normal` kinds are serialised.
    #[serde(default, skip_serializing_if = "TestKind::is_normal")]
    pub kind: TestKind,
}

/// How a test is declared: plainly, over a table of cases, focused so its
/// siblings do not run, skipped, or as a placeholder still to be written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestKind {
    #[default]
    Normal,
    Parameterised,
    Focused,
    Skipped,
    Todo,
}

impl TestKind {
    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

/// Per-file AST analysis output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAnalysis {
    pub path: String,
    pub language: Language,
    pub is_test_file: bool,
    pub findings: Vec<Finding>,
    pub tests: Vec<TestCase>,
    #[serde(default)]
    pub suppressed_findings: usize,
    /// Why the file could not be analysed (e.g. too deeply nested), if so.
    /// An unanalysed file is never silently treated as clean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanalyzed: Option<String>,
}

/// A single AST-derived code mutation candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutant {
    pub id: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub original: String,
    pub replacement: String,
    pub operator: String,
    pub description: String,
}

/// Execution outcome of testing a single mutant in an isolated workspace copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutantStatus {
    Killed,
    Survived,
    Timeout,
    CompileError,
    InfraError,
}

impl MutantStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Killed => "Killed",
            Self::Survived => "Survived",
            Self::Timeout => "Timeout",
            Self::CompileError => "CompileError",
            Self::InfraError => "InfraError",
        }
    }

    /// True if this status is a conclusive behavioral signal (killed or survived).
    pub fn is_conclusive(&self) -> bool {
        matches!(self, Self::Killed | Self::Survived)
    }
}

/// Result of running the test suite against one mutant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutantResult {
    pub mutant: Mutant,
    pub status: MutantStatus,
    pub duration_ms: u64,
}

/// Aggregated mutation testing metrics separating conclusive outcomes from inconclusive ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MutationSummary {
    pub eligible_candidates: usize,
    pub selected_candidates: usize,
    pub tested: usize,
    #[serde(default)]
    pub cached_hits: usize,
    pub killed: usize,
    pub survived: usize,
    pub timeouts: usize,
    pub compile_errors: usize,
    #[serde(default)]
    pub infra_errors: usize,
    /// `killed / (killed + survived) * 100.0`, or `None` when 0 conclusive mutants ran.
    pub conclusive_score_pct: Option<f64>,
    /// `(killed + survived) / tested * 100.0`, or `None` when 0 mutants ran.
    pub conclusive_rate_pct: Option<f64>,
    #[serde(default)]
    pub coverage_guided: bool,
    #[serde(default)]
    pub prioritized_covered_candidates: usize,
    #[serde(default)]
    pub fast_fail_kills: usize,
    pub results: Vec<MutantResult>,
}

/// Business/engineering criticality of a tracked requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Criticality {
    Critical,
    #[default]
    High,
    Medium,
    Low,
}

/// Explicit 6-state evidence status distinguishing failure from missing/inconclusive evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    Verified,
    Failed,
    Weak,
    Inconclusive,
    NotTested,
    NotApplicable,
}

pub type RequirementStatus = EvidenceStatus;

impl EvidenceStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::Failed => "Failed",
            Self::Weak => "Weak",
            Self::Inconclusive => "Inconclusive",
            Self::NotTested => "NotTested",
            Self::NotApplicable => "NotApplicable",
        }
    }
}

/// How strong the evidence behind a requirement is, weakest to strongest.
///
/// * `traced`: mapped tests exist and the suite passed, but individual tests
///   were not observed (the runner's output names no tests).
/// * `tested`: every mapped test was observed running and passing.
/// * `confirmed`: tested, and an oracle check confirmed the tests can fail:
///   mutants in the mapped code were killed with none surviving, or the
///   requirement's behavioural contracts all passed.
///
/// Every level is empirical evidence from observed executions. None of them is
/// a proof of correctness; the name `proven` is reserved for future formal
/// verification adapters. `proven` in old configs and reports is read as
/// `confirmed`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceLevel {
    #[default]
    None,
    Traced,
    Tested,
    #[serde(alias = "proven")]
    Confirmed,
}

impl EvidenceLevel {
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Traced => "traced",
            Self::Tested => "tested",
            Self::Confirmed => "confirmed",
        }
    }
}

/// Observed runtime test-execution state for a verification run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEvidenceStatus {
    Passed,
    Failed,
    ZeroTests,
    NotExecuted,
    TimedOut,
}

impl RuntimeEvidenceStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::ZeroTests => "ZeroTests",
            Self::NotExecuted => "NotExecuted",
            Self::TimedOut => "TimedOut",
        }
    }
}

/// Whether runtime coverage attribution is file-level aggregate only or per-test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoverageAttribution {
    #[default]
    AggregateOnly,
    PerTest,
}

impl CoverageAttribution {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AggregateOnly => "aggregate_only",
            Self::PerTest => "per_test",
        }
    }
}

/// Per-file runtime line & branch coverage parsed from LCOV or Istanbul JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCoverage {
    pub file: String,
    pub lines_instrumented: usize,
    pub lines_executed: usize,
    #[serde(default)]
    pub executed_lines: Vec<usize>,
    #[serde(default)]
    pub missed_lines: Vec<usize>,
    pub branches_instrumented: usize,
    pub branches_executed: usize,
    #[serde(default)]
    pub missed_branch_lines: Vec<usize>,
}

/// Aggregate runtime coverage evidence loaded for a verification run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeEvidenceSummary {
    pub source_format: String,
    pub report_path: String,
    pub attribution: CoverageAttribution,
    pub files_covered: usize,
    pub total_lines_instrumented: usize,
    pub total_lines_executed: usize,
    pub line_coverage_pct: Option<f64>,
    pub total_branches_instrumented: usize,
    pub total_branches_executed: usize,
    pub branch_coverage_pct: Option<f64>,
    pub files: Vec<FileCoverage>,
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// One edge between a requirement/test and a production source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionEdge {
    pub requirement_id: String,
    pub test_name: String,
    pub test_file: String,
    pub target_file: String,
    pub edge_kind: String,
    pub attribution: CoverageAttribution,
    pub lines_executed: Option<usize>,
}

/// Test-to-code dependency graph separating runtime evidence from static attribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionGraph {
    pub attribution: CoverageAttribution,
    pub edges: Vec<ExecutionEdge>,
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// Requirement-scoped mutation evidence metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementMutationEvidence {
    pub candidates: usize,
    pub tested: usize,
    pub killed: usize,
    pub survived: usize,
    pub timeouts: usize,
    pub compile_errors: usize,
    pub infra_errors: usize,
    pub conclusive_score_pct: Option<f64>,
    pub conclusive_rate_pct: Option<f64>,
}

/// Requirement-scoped runtime line and branch coverage metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementCoverageEvidence {
    pub attribution: CoverageAttribution,
    pub matched_files: usize,
    pub lines_instrumented: usize,
    pub lines_executed: usize,
    pub line_coverage_pct: Option<f64>,
    pub branches_instrumented: usize,
    pub branches_executed: usize,
    pub branch_coverage_pct: Option<f64>,
    #[serde(default)]
    pub unexecuted_files: Vec<String>,
    #[serde(default)]
    pub missed_branch_lines: Vec<(String, usize)>,
}

/// Execution outcome for a configured behavioral contract check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractOutcome {
    Passed,
    Failed,
    Error,
    Skipped,
}

impl ContractOutcome {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Passed => "PASSED",
            Self::Failed => "FAILED",
            Self::Error => "ERROR",
            Self::Skipped => "SKIPPED",
        }
    }
}

/// Result of running a behavioral contract check against a running service or adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractResult {
    pub name: String,
    pub requirement_id: String,
    pub target: String,
    pub outcome: ContractOutcome,
    pub status_code: Option<u16>,
    pub duration_ms: u64,
    pub message: String,
}

/// Traceability and evidence breakdown for one configured requirement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementResult {
    pub id: String,
    pub title: String,
    pub criticality: Criticality,
    pub status: EvidenceStatus,
    /// Strength of the evidence; `none` unless the status is Verified or Weak.
    #[serde(default)]
    pub evidence_level: EvidenceLevel,
    pub runtime_evidence: RuntimeEvidenceStatus,
    pub matched_tests: Vec<String>,
    pub total_assertions: usize,
    pub surviving_mutants: usize,
    pub related_findings: usize,
    pub reasons: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
    #[serde(default)]
    pub mutation_evidence: Option<RequirementMutationEvidence>,
    #[serde(default)]
    pub coverage_evidence: Option<RequirementCoverageEvidence>,
    #[serde(default)]
    pub contract_results: Vec<ContractResult>,
}

/// Result of running the configured or auto-detected test suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestRunSummary {
    pub command: String,
    pub passed: bool,
    pub exit_code: i32,
    pub duration_ms: u64,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub zero_tests_detected: bool,
    #[serde(default)]
    pub output_truncated: bool,
    pub stdout_tail: String,
    pub stderr_tail: String,
    /// Per-test outcomes parsed from runner output, when the format names each test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_tests: Option<ObservedTests>,
    /// Configured results files that were not read, with the reason
    /// (written before the run, unreadable, unrecognised).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused_results: Vec<String>,
}

/// Individual test outcomes observed in test-runner output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedTests {
    /// Recognised output formats, e.g. `libtest`, `pytest`, `tap`.
    pub formats: Vec<String>,
    /// False when runner output was truncated, so absence is not conclusive.
    pub complete: bool,
    pub passed: Vec<String>,
    pub failed: Vec<String>,
    pub ignored: Vec<String>,
    /// Results that name the file the test is in (RSpec JSON `file_path`,
    /// CTRF `filePath`, JUnit `file`). They credit only a test in that file,
    /// so two tests sharing a description cannot stand in for each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub located: Vec<LocatedResult>,
}

/// One test result with the source file it reports.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LocatedResult {
    pub name: String,
    pub file: String,
    /// `passed`, `failed` or `ignored`.
    pub outcome: String,
}

/// Explicit policy verdict distinguishing observed failure from inconclusive/missing evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Inconclusive => "INCONCLUSIVE",
        }
    }
}

/// Execution mode governing whether repository commands may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    StaticOnly,
    #[default]
    TrustedLocal,
    Isolated,
    /// Through the Sandbox broker's `broker.exec/v1` contract (OS sandbox,
    /// broker-controlled egress, audited); fails closed without it.
    Brokered,
}

impl ExecutionMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::StaticOnly => "static_only",
            Self::TrustedLocal => "trusted_local",
            Self::Isolated => "isolated",
            Self::Brokered => "brokered",
        }
    }
}

/// Host toolchain & execution environment fingerprint recorded in the artifact manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentManifest {
    pub os: String,
    pub arch: String,
    pub tool_version: String,
    pub rustc_version: Option<String>,
    pub execution_mode: ExecutionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_image: Option<String>,
    pub fingerprint: String,
}

/// Reproducible evidence manifest describing inputs, dependencies, and integrity metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifest {
    pub source_tree_hash: String,
    pub config_digest: String,
    pub dependency_digest: String,
    pub git_commit: Option<String>,
    pub git_dirty: Option<bool>,
    /// Digest of every non-ignored input file before the tests ran (v0.23):
    /// test data, fixtures and build configuration included, which the
    /// source tree hash does not cover. See `artifact::input_tree_digest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tree_digest: Option<String>,
    /// Explicit note on authenticity (e.g. `"unsigned_sha256_integrity_only"`).
    pub authenticity: String,
    pub environment: EnvironmentManifest,
}

/// Actionable remediation step produced for agents and engineers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemediationItem {
    pub priority: u8,
    pub category: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub requirement_id: Option<String>,
    pub title: String,
    pub action: String,
}

/// Cyclomatic complexity for a single production function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionComplexity {
    pub file: String,
    pub name: String,
    pub line: usize,
    pub complexity: usize,
}

/// Code complexity and test assertion-density metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QualityMetrics {
    pub avg_assertions_per_test: f64,
    pub max_function_complexity: usize,
    pub avg_function_complexity: f64,
    pub high_complexity_functions: Vec<FunctionComplexity>,
}

/// Auto-discovered requirement candidate inferred from source modules and tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRequirement {
    pub id: String,
    pub title: String,
    pub files: Vec<String>,
    pub suggested_tests: Vec<String>,
    pub public_symbols: Vec<String>,
    pub covered: bool,
}

/// Detached Ed25519 signature attesting the canonical report integrity digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature_hex: String,
}

/// Version of the serialized [`VerificationReport`] format. Bumped when fields
/// are added or change meaning; readers should accept older versions (new
/// fields have serde defaults).
pub const REPORT_SCHEMA_VERSION: &str = "0.8.0";

/// Complete, reproducible verification report and artifact schema (see `REPORT_SCHEMA_VERSION`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub schema_version: String,
    pub tool_version: String,
    pub generated_at: Timestamp,
    pub project_name: String,
    pub root_path: String,
    pub git_commit: Option<String>,
    #[serde(default)]
    pub diff_base: Option<String>,
    pub source_tree_hash: String,
    /// Canonical SHA-256 integrity digest over the serialized report (signed via `signature` when `--sign-key` is used).
    pub proof_hash: String,
    #[serde(default)]
    pub signature: Option<ArtifactSignature>,
    pub verdict: Verdict,
    /// Heuristic summary score (0–100); NOT a calibrated probability of correctness.
    pub trust_score: u8,
    pub files_scanned: usize,
    pub test_cases_found: usize,
    #[serde(default)]
    pub suppressed_findings: usize,
    pub manifest: ArtifactManifest,
    pub test_run: Option<TestRunSummary>,
    pub findings: Vec<Finding>,
    pub requirements: Vec<RequirementResult>,
    pub mutation: Option<MutationSummary>,
    #[serde(default)]
    pub quality_metrics: Option<QualityMetrics>,
    #[serde(default)]
    pub runtime_evidence: Option<RuntimeEvidenceSummary>,
    #[serde(default)]
    pub execution_graph: Option<ExecutionGraph>,
    #[serde(default)]
    pub contract_results: Vec<ContractResult>,
    pub threshold_failures: Vec<String>,
    #[serde(default)]
    pub inconclusive_gates: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
}
