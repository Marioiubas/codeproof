use crate::language::Language;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Severity of an integrity or test-quality finding.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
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
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Default,
    schemars::JsonSchema,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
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
    // Every description below comes from the rule registry
    // (`crate::rules::RULES`); edit a rule there, not here.

    pub fn label(&self) -> &'static str {
        self.rule().name
    }

    pub fn rule_id(&self) -> &'static str {
        self.rule().id
    }

    pub fn slug(&self) -> &'static str {
        self.rule().slug
    }

    pub fn remediation(&self) -> &'static str {
        self.rule().remediation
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
        crate::rules::default_severity(*self)
    }

    pub fn example_bad(&self) -> &'static str {
        self.rule().example_bad
    }

    pub fn example_good(&self) -> &'static str {
        self.rule().example_good
    }
}

/// A concrete integrity or test-quality issue anchored to an exact AST, data-flow, or runtime span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// The names the runner reports the test under, where they are not its
    /// own: a method of a testify suite is `TestStore/TestGet`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_as: Vec<String>,
    /// The package, modules, classes and `describe` blocks around the test,
    /// outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    /// The names it declares for reports (JUnit's `@DisplayName`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<String>,
    /// All that it asserts is of its own stand-ins, and it is not known
    /// whether the code worked on that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_stand_ins: bool,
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
    /// The lines of the `codeproof:ignore` comments that suppressed one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suppressing_lines: Vec<usize>,
    /// The lines of the tests that check only in a task or a thread that
    /// nothing in them visibly waits for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unwaited: Vec<usize>,
    /// The lines of the tests whose every assertion is in a promise that hands
    /// a failure to a function that was not read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread_handlers: Vec<usize>,
    /// The lines of the tests that may not be what runs under their name, each
    /// with the line that may give it another meaning. With 0, of those that
    /// only store that they fail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rebound: Vec<(usize, usize)>,
    /// The lines of the tests that check only by calls of which two definitions
    /// may be meant, one that checks something and one that does not, each with
    /// the two.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_checks: Vec<(usize, String)>,
    /// The functions that a caught failure is given to and that are not seen to
    /// fail by it: one for each line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub given: Vec<(usize, String)>,
    /// The lines of Java's tests whose every assertion is the keyword
    /// `assert`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_keyword: Vec<usize>,
    /// The lines of Go's examples that print something of which it is not
    /// certain that the code gave it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsure_output: Vec<usize>,
    /// The line of Go's `TestMain`, where it may let a failure pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsure_main: Option<usize>,
    /// The lines of Rust's tests whose every assertion is a macro or a
    /// function that may be the project's and was not found, or not followed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread_checks: Vec<usize>,
    /// The lines of Rust's tests whose every assertion is a `debug_assert`, or
    /// beside one a check that may check nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only_debug: Vec<usize>,
    /// The requirement tags that bind to no test of the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loose_tags: Vec<crate::analyzer::LooseTag>,
    /// Why the file could not be analysed (e.g. too deeply nested), if so.
    /// An unanalysed file is never silently treated as clean.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanalyzed: Option<String>,
}

/// A single AST-derived code mutation candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MutantResult {
    pub mutant: Mutant,
    pub status: MutantStatus,
    pub duration_ms: u64,
}

/// Aggregated mutation testing metrics separating conclusive outcomes from inconclusive ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// `--diff` runs: true when mutants were scoped to the changed
    /// functions that the tests selected by `impact` reach.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub impact_scoped: bool,
    /// `--diff` runs: mutants on changed lines that were not tested because
    /// no test selected by `impact` reaches them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out_of_scope: Vec<SkippedMutant>,
}

/// A mutant left out of a `--diff` run as out of the impact scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SkippedMutant {
    pub id: String,
    pub file: String,
    pub line: usize,
    pub operator: String,
    /// The function the mutant sits in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    pub reason: String,
}

/// Business/engineering criticality of a tracked requirement.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Default,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Criticality {
    Critical,
    #[default]
    High,
    Medium,
    Low,
}

/// Explicit 6-state evidence status distinguishing failure from missing/inconclusive evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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

/// The legacy evidence-level alias `proven`, read as `confirmed` (see
/// [`EvidenceLevel`]); the schemas list it so they accept what serde does.
pub(crate) const LEGACY_LEVEL_ALIAS: &str = "proven";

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
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Default,
    schemars::JsonSchema,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, schemars::JsonSchema,
)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ExecutionGraph {
    pub attribution: CoverageAttribution,
    pub edges: Vec<ExecutionEdge>,
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// Requirement-scoped mutation evidence metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// Skips in an output that does not name each test. Not in the report.
    #[serde(skip)]
    pub skips: RunSkips,
    /// What the sums in the output say of failures. Not in the report.
    #[serde(skip)]
    pub(crate) failures: crate::run_outcome::Failures,
}

/// What an output says of skipped tests without naming those that passed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunSkips {
    /// Those that it names.
    pub named: Vec<SkipNote>,
    /// The tests that it says passed, where it does: the class as it names
    /// it, `pkg.mod.TestA`, and the test's name.
    pub passed: std::collections::BTreeSet<(String, String)>,
    /// Those of them whose own line says so in full, which is evidence. The
    /// others can have passed: something stands between the name and `ok`.
    pub shown: std::collections::BTreeSet<(String, String)>,
    /// How many its summaries count, and how many summaries there are.
    pub counted: usize,
    pub summaries: usize,
    /// A summary is of unittest, which counts a class or module whose set-up
    /// skipped once.
    pub by_unittest: bool,
    /// Its lines name each test, as those of `unittest -v` and `minitest -v`.
    pub verbose: bool,
    /// The languages of the runs of unittest and Minitest in it.
    pub ran: std::collections::BTreeSet<crate::language::Language>,
    /// The runs whose sum says that a test in them passed.
    pub(crate) finished: crate::observed_match::Finished,
    /// The tests that these list as failed at their end.
    pub failed: std::collections::BTreeSet<(String, String)>,
    /// Bun ran the tests.
    pub by_bun: bool,
    /// Results that only tell what was skipped: those of node's `spec`
    /// reporter, or a JUnit report of node among what the run printed.
    pub listed: Option<ObservedTests>,
    /// Of how many runs of node that is, with those in TAP beside it.
    pub(crate) lists: usize,
    /// A JUnit report that another program printed. It can tell of a skip,
    /// and never that a test ran.
    pub printed: Option<ObservedTests>,
    /// Where pytest says that something skipped, `-rs`: the file and line,
    /// and how many tests it skipped.
    pub at: Vec<(String, usize, usize)>,
    /// What each other reporter says.
    pub reported: Vec<ReportedSkips>,
}

/// What a reporter that is no evidence of a pass says of skips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedSkips {
    /// The languages whose tests it runs.
    pub of: Vec<crate::language::Language>,
    /// The tests that it names as passed, and those only as skipped.
    pub results: Option<ObservedTests>,
    /// Those that it names as skipped, and that can have run beside that.
    pub doubtful: Option<ObservedTests>,
    /// It names those that passed, too.
    pub lists: bool,
    /// How many were skipped that it does not name.
    pub counted: usize,
    /// How many runs it shows.
    pub runs: usize,
    /// For each class, how many tests each run of it has and has skipped.
    pub classes: std::collections::BTreeMap<String, Vec<(usize, usize)>>,
}

/// A test that a runner says it skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkipNote {
    pub module: String,
    pub class: String,
    pub name: String,
    pub subtest: Option<String>,
    pub file: String,
    pub line: Option<usize>,
}

impl SkipNote {
    /// `test_a (pkg.mod.TestA.test_a)`, before Python 3.11 `(pkg.mod.TestA)`.
    ///
    /// A module that raised SkipTest when it was loaded is reported as
    /// `test_m (unittest.loader.ModuleSkipped.test_m)`: that is no other than
    /// `setUpModule (test_m)`.
    pub(crate) fn unittest(at: &str, name: &str, subtest: Option<String>) -> Self {
        if at.starts_with("unittest.") && at.contains(".ModuleSkipped") {
            return Self {
                class: name.to_string(),
                name: "setUpModule".to_string(),
                ..Self::default()
            };
        }
        let class = at
            .strip_suffix(name)
            .and_then(|c| c.strip_suffix('.'))
            .unwrap_or(at);
        let (module, class) = class.rsplit_once('.').unwrap_or(("", class));
        Self {
            module: module.to_string(),
            class: class.to_string(),
            name: name.to_string(),
            subtest,
            ..Self::default()
        }
    }
}

/// Individual test outcomes observed in test-runner output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ObservedTests {
    /// Recognised output formats, e.g. `libtest`, `pytest`, `tap`.
    pub formats: Vec<String>,
    /// False when runner output was truncated, so absence is not conclusive.
    pub complete: bool,
    /// By name; a name that several results share is there for each.
    pub passed: Vec<String>,
    pub failed: Vec<String>,
    pub ignored: Vec<String>,
    /// Results that name the file the test is in (RSpec JSON `file_path`,
    /// CTRF `filePath`, JUnit `file`), or the package, class or suite. They
    /// credit only the test they fit best, so two tests sharing a name cannot
    /// stand in for each other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub located: Vec<LocatedResult>,
    /// What only the run itself needs to know. It is not in the report.
    #[serde(skip)]
    pub hints: ResultHints,
}

/// What the results say beyond the outcome of each test.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultHints {
    /// How many results `[1] …` one report has for a class, by the file and
    /// the class that they name: the most of all reports.
    pub first_cases: std::collections::BTreeMap<(String, Vec<String>), u32>,
    /// TAP that says of each result whether it is a test, `type: 'test'`: the
    /// suites are not among them.
    pub without_suites: bool,
    /// pytest's ids can be of another directory than they say: it writes those
    /// of tests outside its `rootdir` as if they were in it. Not so when it
    /// says that this is the root of the project.
    pub moved_ids: bool,
    /// Some of them are of a `rootdir` that is above the project, not there or
    /// not said: from where they start is not known.
    pub unplaced_ids: bool,
    /// The `rootdir` of each run of pytest that says so and is there.
    pub rootdirs: std::collections::BTreeSet<std::path::PathBuf>,
    /// How many tests passed under one name in one run, where these are
    /// several: the most of all runs. pytest writes those of two directories
    /// as if they were in one.
    pub passes: std::collections::BTreeMap<String, u32>,
    /// The paths that one run of a runner reports, for each output that is
    /// certain to be of one run: it takes all of them from one directory.
    pub sessions: Vec<std::collections::BTreeSet<String>>,
    /// The paths that other results name.
    pub other_paths: std::collections::BTreeSet<String>,
    /// Tests on the console with a failure and a later pass: by name, file and
    /// what they are within. Whether that is one test, run again, or two of
    /// one name, only the command tells.
    pub passed_again: std::collections::BTreeSet<(String, String, Vec<String>)>,
    /// What the results files list as failed, or only count.
    pub failed_in_files: Vec<String>,
    /// How many failures they mark as made good by another try.
    pub flaky_in_files: usize,
    /// The passes and skips of one name in one run of a suite, and how many
    /// results of each there are: see [`crate::observed_match::both`]. For a
    /// pass in a suite that was skipped as a whole, also how many of the titles
    /// around it lead to such a suite.
    pub both: std::collections::BTreeMap<LocatedResult, (u32, Vec<usize>)>,
    /// The passes that a report has a failure for, before the test ran again
    /// (`<flakyFailure>`): their names and classes.
    pub flaky: std::collections::BTreeSet<(String, Vec<String>)>,
    /// Nothing but failures and skips of an earlier run: of a test that is
    /// not among them, it says nothing.
    pub only_against: bool,
}

/// One test result with where the runner says the test is.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct LocatedResult {
    pub name: String,
    /// The source file, or the directory of a Go package.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// `passed`, `failed` or `ignored`.
    pub outcome: String,
    /// The package, crate or class it names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub within: Vec<String>,
    /// The suites it is listed under, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suites: Vec<String>,
    /// The line the test is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// How many results say this.
    #[serde(default = "once", skip_serializing_if = "is_once")]
    pub times: u32,
}

fn once() -> u32 {
    1
}

fn is_once(n: &u32) -> bool {
    *n == 1
}

impl ObservedTests {
    /// How many results passed, wherever they are listed.
    pub fn passed_count(&self) -> usize {
        self.count(&self.passed, "passed")
    }

    /// How many results failed, wherever they are listed.
    pub fn failed_count(&self) -> usize {
        self.count(&self.failed, "failed")
    }

    /// A result can be in both lists: by its name, and with where it is.
    fn count(&self, named: &[String], outcome: &str) -> usize {
        let mut by_name: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
        for n in named {
            by_name.entry(n).or_default().0 += 1;
        }
        for r in self.located.iter().filter(|r| r.outcome == outcome) {
            by_name.entry(&r.name).or_default().1 += r.times.max(1) as usize;
        }
        by_name.values().map(|(a, b)| a.max(b)).sum()
    }
}

/// Explicit policy verdict distinguishing observed failure from inconclusive/missing evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, schemars::JsonSchema,
)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// What of the scanned work tree is not in `git_commit`: tracked files
    /// that were edited, and source files that git does not track and the
    /// project does not exclude (at most 20). Absent when git could not say
    /// (1.0.0-rc.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted: Option<Vec<String>>,
    /// Digest of all these files with their content. Absent without any, or
    /// when one could not be read (1.0.0-rc.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncommitted_digest: Option<String>,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FunctionComplexity {
    pub file: String,
    pub name: String,
    pub line: usize,
    pub complexity: usize,
}

/// Code complexity and test assertion-density metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ArtifactSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature_hex: String,
}

/// Version of the serialized [`VerificationReport`] format. Bumped when fields
/// are added or change meaning; readers should accept older versions (new
/// fields have serde defaults).
pub const REPORT_SCHEMA_VERSION: &str = "0.8.3";

/// Complete, reproducible verification report and artifact schema (see `REPORT_SCHEMA_VERSION`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VerificationReport {
    /// Refused on read when it names a schema this release does not read.
    #[serde(deserialize_with = "crate::schemas::de_report_version")]
    #[schemars(with = "String")]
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
    /// The files and lines of the comments that suppressed them, for the
    /// notes of the run: no part of the report.
    #[serde(skip)]
    pub suppressing: std::collections::BTreeSet<(String, usize)>,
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
