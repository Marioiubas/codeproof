use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use codeproof::analyzer::collect_source_files;
use codeproof::artifact::{
    build_environment_manifest_with_isolation, compute_config_digest, compute_dependency_digest,
    compute_source_tree_hash, generate_ed25519_keypair, verify_proof_artifact_with_key,
};
use codeproof::bench::{
    BenchSuite, render_bench_markdown, render_bench_terminal, run_benchmark_suite,
};
use codeproof::compare::{compare_reports, render_diff_markdown, render_diff_terminal};
use codeproof::config::CodeProofConfig;
use codeproof::discover::{
    discover_requirements, render_discovered_terminal, render_discovered_toml,
};
use codeproof::doctor::{render_doctor_terminal, render_rule_explanation, run_doctor};
use codeproof::git_diff::compute_diff_scope;
use codeproof::html::render_html;
use codeproof::mcp::{self, McpConfig};
use codeproof::model::{ExecutionMode, Severity, Verdict, VerificationReport};
use codeproof::mutation::{MutationOptions, run_mutation_testing};
use codeproof::report::{
    render_findings_terminal, render_markdown, render_mutation_terminal, render_terminal,
};
use codeproof::sarif::render_sarif;
use codeproof::term;
use codeproof::verifier::{VerifyOptions, resolve_execution_policy, scan_only, verify_project};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

// These take the place of the standard macros in the whole program, which
// panic when nobody reads the output any more: that hid the verdict behind
// exit 2 (1.0.0-rc.8 audit). See `codeproof::term::print`.
macro_rules! print {
    ($($arg:tt)*) => { codeproof::term::print(format_args!($($arg)*)) };
}
macro_rules! println {
    ($($arg:tt)*) => { print!("{}\n", format_args!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { codeproof::term::tell(format_args!($($arg)*)) };
}

/// Prints one message on one line of standard output. Names in it come from
/// the change under review: their line breaks and control characters are
/// shown, not obeyed.
macro_rules! say {
    ($($arg:tt)*) => {
        println!("{}", codeproof::term::sanitize(&format!($($arg)*)))
    };
}

/// [`say`] for standard error.
macro_rules! note {
    ($($arg:tt)*) => {
        eprintln!("{}", codeproof::term::sanitize(&format!($($arg)*)))
    };
}

mod accept_cli;

#[derive(Debug, Parser)]
#[command(
    name = "codeproof",
    version,
    about = "Evidence-based verification engine for software claims"
)]
struct Cli {
    /// When to use colour: auto (only on an interactive terminal; honours NO_COLOR), always, or never
    #[arg(long, value_enum, global = true, default_value_t = ColorArg::Auto)]
    color: ColorArg,
    /// Write OpenTelemetry spans of this run to FILE (OTLP/JSON, one export
    /// request per line, appended). Also `CODEPROOF_OTEL_FILE`.
    #[arg(long, global = true, value_name = "FILE")]
    otel_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ColorArg {
    Auto,
    Always,
    Never,
}

/// Minimum recorded verdict accepted by `check-proof --require-verdict`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum RequiredVerdict {
    /// Only PASS is accepted
    Pass,
    /// PASS or INCONCLUSIVE are accepted
    NotFail,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Terminal,
    Json,
    Markdown,
    Sarif,
    Html,
}

/// The lowest finding severity that makes `scan` exit 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum FailOn {
    Critical,
    High,
    Medium,
    Low,
    /// Never fail on findings (unanalysed files still exit 3).
    None,
}

impl FailOn {
    fn blocks(self, s: Severity) -> bool {
        let rank = |s: Severity| match s {
            Severity::Critical => 0,
            Severity::High => 1,
            Severity::Medium => 2,
            Severity::Low => 3,
        };
        let limit = match self {
            Self::Critical => 0,
            Self::High => 1,
            Self::Medium => 2,
            Self::Low => 3,
            Self::None => return false,
        };
        rank(s) <= limit
    }
}

/// Formats `scan` can produce.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum ScanFormat {
    Terminal,
    Json,
    Markdown,
    Sarif,
    /// GitHub Actions workflow commands (inline PR annotations)
    Github,
    /// GitLab Code Quality report (JSON)
    Gitlab,
}

/// Formats for commands with terminal, JSON and Markdown renderers.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum TextFormat {
    Terminal,
    Json,
    Markdown,
}

/// Formats for commands with terminal and JSON renderers only.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum BasicFormat {
    Terminal,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RulesFormat {
    Terminal,
    Json,
    Markdown,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DiscoverFormat {
    Terminal,
    Toml,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ExecModeArg {
    StaticOnly,
    TrustedLocal,
    Isolated,
    /// Through the Sandbox broker (`broker exec`); set `CODEPROOF_BROKER` and
    /// `CODEPROOF_BROKER_NETWORK` to choose the binary and egress ids
    Brokered,
}

impl From<ExecModeArg> for ExecutionMode {
    fn from(arg: ExecModeArg) -> Self {
        match arg {
            ExecModeArg::StaticOnly => ExecutionMode::StaticOnly,
            ExecModeArg::TrustedLocal => ExecutionMode::TrustedLocal,
            ExecModeArg::Isolated => ExecutionMode::Isolated,
            ExecModeArg::Brokered => ExecutionMode::Brokered,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum BenchSuiteArg {
    Regression,
    Dev,
    Heldout,
    All,
    Accuracy,
}

impl From<BenchSuiteArg> for BenchSuite {
    fn from(arg: BenchSuiteArg) -> Self {
        match arg {
            BenchSuiteArg::Regression => BenchSuite::Regression,
            BenchSuiteArg::Dev => BenchSuite::Dev,
            BenchSuiteArg::Heldout => BenchSuite::Heldout,
            BenchSuiteArg::All => BenchSuite::All,
            BenchSuiteArg::Accuracy => BenchSuite::Accuracy,
        }
    }
}

// Parsed once per run, so variant size does not matter; `PathBuf` is larger
// on Windows, where the lint would otherwise fire.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
enum Commands {
    /// Run verification: AST integrity scan, tests, requirements traceability, and optional mutation testing
    Verify {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Optional path to codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Terminal)]
        format: OutputFormat,
        /// Optional file path to write the rendered output to instead of stdout
        #[arg(long)]
        output: Option<PathBuf>,
        /// Run AST-guided mutation testing in isolated workspace copies
        #[arg(long)]
        mutate: bool,
        /// Maximum number of mutants to test
        #[arg(long, default_value_t = 25)]
        max_mutants: usize,
        /// Only mutate files matching this substring
        #[arg(long)]
        filter: Option<String>,
        /// Scope mutation testing to lines changed relative to this git ref (e.g. HEAD, main)
        #[arg(long)]
        diff: Option<String>,
        /// With --diff, mutate every changed line, including code that no
        /// test `impact` selects can reach (0.36 behaviour)
        #[arg(long)]
        no_impact_scope: bool,
        /// In a workspace (`[workspace]` in codeproof.toml), verify only the
        /// members a change against this git ref affects: those with a
        /// changed file, and the members that depend on them
        #[arg(long)]
        affected: Option<String>,
        /// Worker count for analysis and mutation testing (0 = auto)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Execution mode (`static-only`, `trusted-local`, `isolated`)
        #[arg(long, value_enum, default_value_t = ExecModeArg::TrustedLocal)]
        exec_mode: ExecModeArg,
        /// Skip executing the baseline test suite
        #[arg(long)]
        skip_tests: bool,
        /// Disable the per-file analysis cache and content-addressed mutant caching
        #[arg(long)]
        no_cache: bool,
        /// Do not write `.codeproof/report.json`
        #[arg(long)]
        no_artifact: bool,
        /// Path to runtime LCOV or Istanbul/Vitest coverage report
        #[arg(long)]
        coverage: Option<PathBuf>,
        /// Execute configured behavioral contracts from codeproof.toml
        #[arg(long)]
        run_contracts: bool,
        /// Override base URL for HTTP behavioral contracts
        #[arg(long)]
        contract_base_url: Option<String>,
        /// Allow non-loopback hosts when running behavioral contracts
        #[arg(long)]
        allow_remote_contracts: bool,
        /// Optional Ed25519 private key PEM path to sign `.codeproof/report.json`
        #[arg(long)]
        sign_key: Option<PathBuf>,
        /// Always run the full test suite for each mutant instead of two-stage fast-fail
        #[arg(long)]
        full_suite: bool,
        /// Container image for `--exec-mode isolated` (Docker/Podman)
        #[arg(long)]
        container_image: Option<String>,
        /// Preferred container runtime (`docker` or `podman`) for `--exec-mode isolated`
        #[arg(long)]
        container_runtime: Option<String>,
        /// Automatically collect runtime coverage (via `[project].coverage_command` or native Node.js V8 per-test runner)
        #[arg(long)]
        collect_coverage: bool,
        /// Baseline `.codeproof/report.json` path for diff invalidation context (`CP014`)
        #[arg(long)]
        baseline: Option<PathBuf>,
    },
    /// Fast tree-sitter AST scan for placeholders, secrets, skipped tests, tautologies, and swallowed errors
    Scan {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Optional path to codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = ScanFormat::Terminal)]
        format: ScanFormat,
        /// Only report findings in files changed since this git ref (e.g. the
        /// PR base SHA), and those that the change causes in other files
        #[arg(long)]
        diff: Option<String>,
        /// Optional file path to write the rendered output to
        #[arg(long)]
        output: Option<PathBuf>,
        /// Exit 1 when a finding of this severity or worse is reported
        #[arg(long, value_enum, default_value_t = FailOn::High)]
        fail_on: FailOn,
        /// Analysis worker threads (0 = one per core). The report is the same for every count
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Do not read or write the per-file analysis cache
        #[arg(long)]
        no_cache: bool,
    },
    /// Run AST-guided mutation testing in isolated workspace copies
    Mutate {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Optional path to codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Maximum number of mutants to test
        #[arg(long, default_value_t = 25)]
        max_mutants: usize,
        /// Only mutate files matching this substring
        #[arg(long)]
        filter: Option<String>,
        /// Scope mutation testing to lines changed relative to this git ref
        #[arg(long)]
        diff: Option<String>,
        /// With --diff, mutate every changed line, including code that no
        /// test `impact` selects can reach (0.36 behaviour)
        #[arg(long)]
        no_impact_scope: bool,
        /// Parallel mutation worker count (0 = auto)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Execution mode (`static-only`, `trusted-local`, `isolated`)
        #[arg(long, value_enum, default_value_t = ExecModeArg::TrustedLocal)]
        exec_mode: ExecModeArg,
        /// Container image for `--exec-mode isolated` (Docker/Podman)
        #[arg(long)]
        container_image: Option<String>,
        /// Preferred container runtime (`docker` or `podman`) for `--exec-mode isolated`
        #[arg(long)]
        container_runtime: Option<String>,
        /// Disable content-addressed mutant caching
        #[arg(long)]
        no_cache: bool,
        /// Always run the full test suite for each mutant instead of fast-fail filtering
        #[arg(long)]
        full_suite: bool,
        /// Output format
        #[arg(long, value_enum, default_value_t = TextFormat::Terminal)]
        format: TextFormat,
        /// Optional file path to write the rendered output to
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Initialize a starter `codeproof.toml` in the target repository
    Init {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Overwrite existing codeproof.toml
        #[arg(long)]
        force: bool,
    },
    /// Generate an Ed25519 PEM keypair for signing verification reports
    Keygen {
        /// Output directory for `codeproof-ed25519.pem` and `codeproof-ed25519.pub.pem`
        #[arg(long, default_value = ".")]
        out_dir: PathBuf,
    },
    /// Verify SHA-256 integrity digest, freshness, and optional Ed25519 signature of `.codeproof/report.json`
    CheckProof {
        /// Path to the report JSON artifact (defaults to `<path>/.codeproof/report.json`)
        #[arg(long)]
        artifact: Option<PathBuf>,
        /// Optional path to codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Optional Ed25519 public key PEM path to cryptographically verify `report.signature`
        #[arg(long)]
        verify_key: Option<PathBuf>,
        /// Output format (`terminal` or `json`)
        #[arg(long, value_enum, default_value_t = BasicFormat::Terminal)]
        format: BasicFormat,
        /// Also fail (exit 1) unless the recorded verdict is PASS. Without this,
        /// check-proof only checks integrity and freshness, so a fresh, intact
        /// FAIL report exits 0.
        #[arg(long, value_enum)]
        require_verdict: Option<RequiredVerdict>,
        /// Also fail unless the report carries a signature that verifies against --verify-key
        #[arg(long, requires = "verify_key")]
        require_signature: bool,
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Re-render a saved report JSON in another format without re-running verification
    Render {
        /// VerificationReport JSON (for example `.codeproof/report.json`)
        #[arg(long)]
        from: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Terminal)]
        format: OutputFormat,
        /// Optional file path to write the rendered output to
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Compare a baseline report JSON against a current report JSON and flag regressions
    Compare {
        /// Baseline VerificationReport JSON path
        baseline: PathBuf,
        /// Current VerificationReport JSON path
        current: PathBuf,
        /// Output format (`terminal`, `json`, or `markdown`)
        #[arg(long, value_enum, default_value_t = TextFormat::Terminal)]
        format: TextFormat,
        /// Optional file path to write comparison output
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Auto-discover candidate requirements from public symbols and tests
    Discover {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Optional path to existing codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Output format (`terminal`, `toml`, or `json`)
        #[arg(long, value_enum, default_value_t = DiscoverFormat::Terminal)]
        format: DiscoverFormat,
        /// Write discovered configuration directly to `<path>/codeproof.toml`
        #[arg(long)]
        write: bool,
        /// Overwrite existing codeproof.toml when `--write` is passed
        #[arg(long)]
        force: bool,
    },
    /// Watch repository files and re-run verification automatically on edits
    Watch {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Optional path to codeproof.toml
        #[arg(long)]
        config: Option<PathBuf>,
        /// Polling interval in milliseconds
        #[arg(long, default_value_t = 1000)]
        interval: u64,
        /// Run AST-guided mutation testing on each change
        #[arg(long)]
        mutate: bool,
        /// Maximum mutants when `--mutate` is enabled
        #[arg(long, default_value_t = 25)]
        max_mutants: usize,
        /// Stop after N verification cycles (0 = run continuously until interrupted)
        #[arg(long, default_value_t = 0)]
        max_cycles: usize,
    },
    /// Explain a CodeProof rule (`CP001`..`CP017`, `CP100`, `CP101`, or `all`)
    Explain {
        /// Rule ID, slug, or `all`
        rule: String,
    },
    /// Print the JSON Schema of an artifact, list them, or write them all
    Schema {
        /// Artifact name (see `--list`)
        name: Option<String>,
        /// List the artifacts, their version fields and current versions
        #[arg(long, conflicts_with_all = ["name", "write"])]
        list: bool,
        /// Write every schema into DIR as `<name>.schema.json`
        #[arg(long, value_name = "DIR", conflicts_with = "name")]
        write: Option<PathBuf>,
        /// With `--write`: write nothing, and exit 1 if a schema file differs or is missing
        #[arg(long, requires = "write")]
        check: bool,
    },
    /// List the rule registry, or regenerate the documentation made from it
    Rules {
        /// Output format (`terminal`, `json`, or `markdown`)
        #[arg(long, value_enum, default_value_t = RulesFormat::Terminal)]
        format: RulesFormat,
        /// Regenerate README.md's rule table and docs/RULES.md in DIR from the registry
        #[arg(long, value_name = "DIR")]
        sync_docs: Option<PathBuf>,
        /// With `--sync-docs`: write nothing, and exit 1 if a generated file differs
        #[arg(long, requires = "sync_docs")]
        check: bool,
    },
    /// Diagnose local toolchain, git, config, and grammar readiness
    Doctor {
        /// Repository root path
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Output format (`terminal` or `json`)
        #[arg(long, value_enum, default_value_t = BasicFormat::Terminal)]
        format: BasicFormat,
    },
    /// Run the CodeProof Bench accuracy harness and report Precision, Recall, F1, and 95% CIs
    Bench {
        /// Benchmark suite to evaluate (`regression`, `dev`, `heldout`,
        /// `all`, or `accuracy`: every rule measured, failing when a rule
        /// or a (rule, language) pair has too few cases)
        #[arg(long, value_enum, default_value_t = BenchSuiteArg::Regression)]
        suite: BenchSuiteArg,
        /// Path to an external JSON corpus file (required for `--suite
        /// heldout`); for `--suite accuracy`, the case directory (default
        /// `fixtures/bench`)
        #[arg(long)]
        corpus: Option<PathBuf>,
        /// With `--output`: compare the output with the file instead of
        /// writing it, and exit 1 if they differ (for generated docs)
        #[arg(long, requires = "output")]
        check: bool,
        /// Output format (`terminal`, `json`, or `markdown`)
        #[arg(long, value_enum, default_value_t = TextFormat::Terminal)]
        format: TextFormat,
        /// Optional file path to write benchmark output
        #[arg(long)]
        output: Option<PathBuf>,
        /// Time the analysis pipeline on a generated repository instead of
        /// scoring the rules: cold and warm scans, speed-up, cache hit rate,
        /// peak memory, and byte-identity across worker counts
        #[arg(long)]
        perf: bool,
        /// Files in the generated repository for `--perf`
        #[arg(long, default_value_t = 1000, requires = "perf")]
        files: usize,
        /// Worker threads for the parallel runs of `--perf` (0 = one per core)
        #[arg(long, default_value_t = 0, requires = "perf")]
        jobs: usize,
        /// Only write the generated repository of `--perf` to this directory
        /// (which must not exist), so it can be scanned by hand
        #[arg(long, requires = "perf")]
        generate: Option<PathBuf>,
    },
    /// Show the repository symbol index: imports resolved per language,
    /// definitions summarized as asserting or not, and every import it
    /// abstained on
    Index {
        /// Repository root to index
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, value_enum, default_value_t = BasicFormat::Terminal)]
        format: BasicFormat,
        /// Worker threads (0 = one per core)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
    },
    /// Select the test files a change can affect, through the import
    /// graph. Conservative: what cannot be scoped selects every test
    Impact {
        /// Repository root
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Git revision to compare the working tree against
        #[arg(long)]
        base: String,
        #[arg(long, value_enum, default_value_t = BasicFormat::Terminal)]
        format: BasicFormat,
        /// Worker threads (0 = one per core)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
    },
    /// Convert a verification report into a unified acceptance report (schema 1.1)
    Evidence(accept_cli::EvidenceArgs),
    /// Evaluate evidence against a release policy: accept (0), block (1) or escalate (3)
    Gate(accept_cli::GateArgs),
    /// Sign an approval for a change that modifies policy-protected paths
    Approve(accept_cli::ApproveArgs),
    /// Check the integrity (and optionally the signature) of a gate decision record
    CheckDecision(accept_cli::CheckDecisionArgs),
    /// Seal (and optionally sign) an acceptance report so a gate can tell
    /// whether it was altered after it was written
    Seal(accept_cli::SealArgs),
    /// Serve the versioned JSON verification API (one request per line on stdin)
    Api(accept_cli::ApiArgs),
    /// Evaluate models, agents and datasets into acceptance reports
    Eval {
        #[command(subcommand)]
        command: accept_cli::EvalCommand,
    },
    /// Run the test command on a ComputeMesh worker (pinned coordinator from
    /// CMESH_COORDINATOR / CMESH_FINGERPRINT / CMESH_ADMIN_TOKEN)
    Remote(accept_cli::RemoteArgs),
    /// Compare a current acceptance report with a baseline; a confirmed
    /// regression opens an incident (exit 1) rather than gating a deploy
    Monitor(accept_cli::MonitorArgs),
    /// Lock golden datasets by digest and check them
    Golden {
        #[command(subcommand)]
        command: accept_cli::GoldenCommand,
    },
    /// Verify infrastructure: runtime health probes
    Infra {
        #[command(subcommand)]
        command: accept_cli::InfraCommand,
    },
    /// Import another tool's output as an acceptance report
    Import {
        #[command(subcommand)]
        source: accept_cli::ImportSource,
    },
    /// Check that a fresh gate decision about a fix is independent and
    /// comparable to the decision it remediates
    Remediation(accept_cli::RemediationArgs),
    /// Evaluation marketplace: build, sign, index, search, install and verify
    /// packs of benchmarks, contracts and policies
    Pack {
        #[command(subcommand)]
        command: accept_cli::PackCommand,
    },
    /// Sign or verify a file for a purpose (reviewer labels, golden-set additions)
    Attest {
        #[command(subcommand)]
        command: accept_cli::AttestCommand,
    },
    /// Export evidence or a gate decision to another system's format
    Export {
        #[command(subcommand)]
        target: accept_cli::ExportTarget,
    },
    /// Transparency log of gate decisions and approvals: append, verify,
    /// checkpoint, export
    Audit {
        #[command(subcommand)]
        command: accept_cli::AuditCommand,
    },
    /// Organisation policy layers: merge org → team → repo, only stricter
    Policy {
        #[command(subcommand)]
        command: accept_cli::PolicyCommand,
    },
    /// Fleet view over many repositories' stored reports
    Fleet {
        #[command(subcommand)]
        command: accept_cli::FleetCommand,
    },
    /// Language server over stdio: scan findings as editor diagnostics
    Lsp,
    /// Start the Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio
    Mcp {
        /// Restrict all MCP tool file access to this workspace root (defaults to current working directory)
        #[arg(long)]
        allow_root: Option<PathBuf>,
        /// Allow MCP clients to execute the repository's test command, mutations
        /// and contracts. Off by default: an agent connected to the server can
        /// otherwise run arbitrary repository-supplied commands.
        #[arg(long, conflicts_with = "read_only")]
        allow_exec: bool,
        /// Kept for compatibility: read-only is now the default
        #[arg(long, hide = true)]
        read_only: bool,
    },
}

fn main() -> ExitCode {
    // SIGINT/SIGTERM kill a running test command's process group, remove
    // its container and workspace copy, then end the process with the
    // signal (docs/ISOLATED_EXECUTION.md).
    codeproof::interrupt::install();
    // Every command may walk repository syntax trees (verify, discover,
    // mutate, api, mcp): run it on the analysis stack.
    let outcome = std::thread::Builder::new()
        .stack_size(codeproof::analyzer::ANALYSIS_STACK)
        .spawn(run)
        .map_err(anyhow::Error::from)
        .and_then(|h| {
            // A panic has already printed its message; it is an internal
            // error and exits 2 like any other (docs/EXIT_CODES.md), not
            // with the runtime's 101.
            h.join().unwrap_or_else(|_| {
                Err(anyhow::anyhow!(
                    "internal error (the panic above); please report it"
                ))
            })
        });
    // Interrupted: an error caused by the cleanup (a removed copy) is not
    // reported; the cleanup ends the process with the signal.
    codeproof::interrupt::park_if_interrupted();
    let outcome = outcome.and_then(|code| match term::stdout_error() {
        Some(e) => Err(anyhow::anyhow!("cannot write to standard output: {e}")),
        None => Ok(code),
    });
    match outcome {
        Ok(code) => code,
        Err(err) => {
            // Errors can quote repository content: never let it reach the
            // terminal raw.
            eprintln!(
                "codeproof error: {}",
                term::neutralize(&term::strip_ansi(&format!("{err:#}")))
                    // A name with a line break cannot begin a line.
                    .replace('\n', "\n  ")
            );
            ExitCode::from(2)
        }
    }
}

/// Prints a value as JSON that no text in it can make invalid.
fn print_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<()> {
    let json = serde_json::to_string_pretty(value)?;
    println!("{}", term::json_visible(&json));
    Ok(())
}

fn emit_output(content: String, output_path: Option<&Path>) -> Result<()> {
    match output_path {
        Some(path) => {
            // Files never get escape codes unless colour was forced.
            let content = if term::color_enabled() {
                content
            } else {
                term::strip_ansi(&content)
            };
            codeproof::output::write_file(path, content)?;
        }
        None => print!("{}", term::for_stdout(&content)),
    }
    Ok(())
}

fn verdict_exit_code(verdict: Verdict) -> ExitCode {
    match verdict {
        Verdict::Pass => ExitCode::SUCCESS,
        Verdict::Fail => ExitCode::from(1),
        Verdict::Inconclusive => ExitCode::from(3),
    }
}

/// Says which commit a name stands for, so a comparison with the wrong one
/// can be seen. What cannot be resolved is an error where it is used.
fn note_base(root: &Path, base: &str) {
    if let Ok(commit) = codeproof::git::resolve_commit(root, base)
        && commit != base
    {
        note!("note: comparing with {base}, which is commit {commit}");
    }
}

/// Sets how repositories are analysed for this process: `jobs` workers
/// (0 = one per core) and the per-file cache in the user's cache directory,
/// unless `no_cache` or `CODEPROOF_NO_CACHE` is set.
fn set_analysis_options(jobs: usize, no_cache: bool) {
    let disabled =
        no_cache || std::env::var_os("CODEPROOF_NO_CACHE").is_some_and(|v| !v.is_empty());
    let cache_dir = if disabled {
        None
    } else {
        codeproof::analysis_cache::default_cache_dir()
    };
    codeproof::analyzer::set_default_analysis_options(codeproof::analyzer::AnalysisOptions::new(
        jobs, cache_dir,
    ));
}

/// Refuses to write over a file that the command was given to read, before it
/// is run.
///
/// The gate refuses every one. Other commands write only once they have read
/// everything, so a report can be replaced by one made from it; they refuse
/// what says whom or what to trust: keys, policies, revocation lists, logs.
fn refuse_inputs_as_output(command: &clap::Command, matches: &clap::ArgMatches) -> Result<()> {
    let (mut command, mut matches) = (command, matches);
    while let Some((name, inner)) = matches.subcommand() {
        let Some(sub) = command.find_subcommand(name) else {
            break;
        };
        (command, matches) = (sub, inner);
    }
    let gate = command.get_name() == "gate";
    let option = |arg: &clap::Arg| match arg.get_long() {
        Some(long) => format!("--{long}"),
        None => format!("<{}>", arg.get_id().as_str().to_uppercase()),
    };
    // (what it is given as, the file, whether it is written)
    let mut files: Vec<(String, PathBuf, bool)> = Vec::new();
    for arg in command.get_arguments() {
        let id = arg.get_id().as_str();
        let written = matches!(id, "output" | "decision_out" | "queue");
        let trusted = id.contains("key")
            || id.contains("polic")
            || id.contains("layer")
            || matches!(
                id,
                "revoked" | "log" | "config" | "approval" | "attestation"
            );
        // The gate knows the names of its log better.
        if !written && !trusted && !gate || gate && id == "log" {
            continue;
        }
        if let Ok(Some(paths)) = matches.try_get_many::<PathBuf>(id) {
            files.extend(paths.map(|p| (option(arg), p.clone(), written)));
        }
        if let Ok(Some(named)) = matches.try_get_many::<(String, PathBuf)>(id) {
            files.extend(named.map(|(_, p)| (option(arg), p.clone(), written)));
        }
    }
    for (to, out, _) in files.iter().filter(|(_, _, written)| *written) {
        for (what, input, _) in files.iter().filter(|(_, _, written)| !*written) {
            // `command:/path/to/signer`
            let program = input.to_str().and_then(|s| s.strip_prefix("command:"));
            let input = program.map_or(input.as_path(), Path::new);
            codeproof::output::refuse_input(to, out, what, input)?;
        }
    }
    Ok(())
}

fn run() -> Result<ExitCode> {
    use clap::{CommandFactory, FromArgMatches};
    let mut command = Cli::command();
    let matches = command.get_matches_mut();
    let name = format!(
        "codeproof {}",
        matches.subcommand_name().unwrap_or_default()
    );
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    term::init(match cli.color {
        ColorArg::Auto => term::ColorChoice::Auto,
        ColorArg::Always => term::ColorChoice::Always,
        ColorArg::Never => term::ColorChoice::Never,
    });
    match &cli.otel_file {
        Some(p) => codeproof::telemetry::configure_file(p),
        None => codeproof::telemetry::configure_from_env(),
    }
    let outcome = {
        let mut span = codeproof::telemetry::span(&name);
        let outcome =
            refuse_inputs_as_output(&command, &matches).and_then(|()| run_command(cli.command));
        match &outcome {
            Ok(code) => span.attr("codeproof.exit_code", format!("{code:?}")),
            Err(e) => span.error(&format!("{e:#}")),
        }
        outcome
    };
    if let Err(e) = codeproof::telemetry::flush() {
        note!("codeproof: warning: spans not written: {e:#}");
    }
    outcome
}

fn run_command(command: Commands) -> Result<ExitCode> {
    set_analysis_options(0, false);
    match command {
        Commands::Verify {
            path,
            config,
            no_impact_scope,
            format,
            output,
            mutate,
            max_mutants,
            filter,
            diff,
            affected,
            jobs,
            exec_mode,
            skip_tests,
            no_cache,
            no_artifact,
            coverage,
            run_contracts,
            contract_base_url,
            allow_remote_contracts,
            sign_key,
            full_suite,
            container_image,
            container_runtime,
            collect_coverage,
            baseline,
        } => {
            set_analysis_options(jobs, no_cache);
            let execution_mode: ExecutionMode = exec_mode.into();
            let opts = VerifyOptions {
                root: path,
                config_path: config,
                run_tests: !skip_tests && execution_mode != ExecutionMode::StaticOnly,
                run_mutation: mutate,
                max_mutants,
                mutation_filter: filter,
                diff_ref: diff,
                jobs,
                use_cache: !no_cache,
                cache_path: None,
                write_artifact: !no_artifact,
                execution_mode,
                coverage_path: coverage,
                run_contracts,
                contract_base_url,
                allow_remote_contracts,
                sign_key,
                full_suite_mutation: full_suite,
                impact_scope: !no_impact_scope,
                container_image,
                container_runtime,
                collect_coverage,
                baseline_report: baseline,
            };
            let ws_root = codeproof::verifier::resolve_project_root(&opts.root)?;
            for base in opts.diff_ref.iter().chain(&affected) {
                note_base(&ws_root, base);
            }
            let (ws_config, ws_path) =
                codeproof::config::CodeProofConfig::load(&ws_root, opts.config_path.as_deref())?;
            if let Some(ws) = &ws_config.workspace {
                if let Some(path) = &ws_path {
                    codeproof::workspace::check_root_config(path)?;
                }
                let report = codeproof::workspace::verify_workspace(
                    &ws_root,
                    ws,
                    &opts,
                    affected.as_deref(),
                )?;
                let rendered = match format {
                    OutputFormat::Json => format!("{}\n", serde_json::to_string_pretty(&report)?),
                    OutputFormat::Terminal | OutputFormat::Markdown => {
                        codeproof::workspace::render_workspace(&report)
                    }
                    OutputFormat::Sarif | OutputFormat::Html => anyhow::bail!(
                        "a workspace report is rendered as terminal, markdown or json; verify a member for SARIF or HTML"
                    ),
                };
                emit_output(rendered, output.as_deref())?;
                return Ok(verdict_exit_code(report.verdict));
            }
            if affected.is_some() {
                anyhow::bail!(
                    "--affected needs a workspace: add `[workspace] members = [...]` to codeproof.toml"
                );
            }
            let report = verify_project(&opts)?;
            let rendered = match format {
                OutputFormat::Terminal => render_terminal(&report),
                OutputFormat::Json => format!("{}\n", serde_json::to_string_pretty(&report)?),
                OutputFormat::Markdown => render_markdown(&report),
                OutputFormat::Sarif => format!("{}\n", render_sarif(&report)?),
                OutputFormat::Html => render_html(&report),
            };
            emit_output(rendered, output.as_deref())?;
            let idle =
                codeproof::analyzer::idle_markers(&ws_root, &report.findings, &report.suppressing);
            for note in codeproof::analyzer::idle_markers_notes(&idle) {
                note!("note: {note}");
            }
            // A requirement without a test may have lost its tag.
            let untested: Vec<&str> = report
                .requirements
                .iter()
                .filter(|r| r.matched_tests.is_empty())
                .map(|r| r.id.as_str())
                .collect();
            if !untested.is_empty() {
                let (files, analyses) = codeproof::analyzer::analyze_repo(&ws_root, &ws_config)?;
                let tests: Vec<_> = analyses.into_iter().flat_map(|a| a.tests).collect();
                let mut tags = codeproof::analyzer::unbound_tags(&files, &tests);
                tags.retain(|t| untested.iter().any(|id| id.eq_ignore_ascii_case(&t.id)));
                for note in codeproof::analyzer::unbound_tags_notes(&tags) {
                    note!("note: {note}");
                }
            }
            Ok(verdict_exit_code(report.verdict))
        }
        Commands::Scan {
            path,
            config,
            format,
            diff,
            output,
            fail_on,
            jobs,
            no_cache,
        } => {
            set_analysis_options(jobs, no_cache);
            let mut scan = scan_only(&path, config.as_deref())?;
            if let Some(ref base) = diff {
                let root = codeproof::verifier::resolve_project_root(&path)?;
                note_base(&root, base);
                let scope = codeproof::git_diff::compute_diff_scope(&root, base)?;
                let (mut shown, elsewhere): (Vec<_>, Vec<_>) = scan
                    .findings
                    .into_iter()
                    .partition(|f| scope.touches_file(&f.file));
                let caused = codeproof::analyzer::findings_caused_elsewhere(
                    &root,
                    config.as_deref(),
                    &scan.config,
                    &scan.files,
                    &elsewhere,
                    base,
                )?;
                for path in &caused.unreadable {
                    note!(
                        "note: what the submodule {path} held before this change could not be read, so every finding in a file that names it is shown; fetch its history to compare"
                    );
                }
                for path in &caused.absent {
                    note!(
                        "note: this change moves the submodule {path}, which is not checked out, so what it does to the tests here is not known; run `git submodule update --init` to compare"
                    );
                }
                if let Some(why) = &caused.not_judged {
                    note!(
                        "note: the base could not be judged by its own configuration ({}), so findings in files this change does not touch are shown whether they are new or not",
                        term::sanitize(why)
                    );
                }
                let caused = caused.findings;
                let old = elsewhere.len() - caused.len();
                if old > 0 {
                    note!(
                        "note: {old} finding(s) in files this change does not touch were there before it and are not shown; run without --diff to see them"
                    );
                }
                shown.extend(caused);
                shown.sort_by(|a, b| {
                    a.severity
                        .cmp(&b.severity)
                        .then_with(|| a.file.cmp(&b.file))
                        .then_with(|| a.line.cmp(&b.line))
                });
                scan.findings = shown;
            }
            let unbound = codeproof::analyzer::unbound_tags(&scan.files, &scan.tests);
            let root = codeproof::verifier::resolve_project_root(&path)?;
            if let Some(base) = &diff {
                use codeproof::analyzer::lost_tests_notes;
                for note in lost_tests_notes(&root, &scan.config, &scan.tests, base)? {
                    note!("note: {}", term::sanitize(&note));
                }
            }
            let idle = codeproof::analyzer::idle_markers(&root, &scan.findings, &scan.suppressing);
            let rendered = match format {
                ScanFormat::Terminal => format!(
                    "Scanned {} file(s), discovered {} test case(s) ({} suppressed).\n{}\n{}",
                    scan.files.len(),
                    scan.tests.len(),
                    scan.suppressed_findings,
                    scan.unanalyzed
                        .iter()
                        .map(|(p, r)| format!(
                            "INCONCLUSIVE {}: not analysed: {}\n",
                            codeproof::term::sanitize(p),
                            r
                        ))
                        .collect::<String>(),
                    render_findings_terminal(&scan.findings)
                ),
                ScanFormat::Sarif => format!(
                    "{}\n",
                    codeproof::sarif::render_sarif_scan(
                        &scan.findings,
                        None,
                        env!("CARGO_PKG_VERSION"),
                        &codeproof::sarif::repo_prefix(&codeproof::verifier::resolve_project_root(
                            &path
                        )?),
                        &scan.unanalyzed
                    )?
                ),
                ScanFormat::Json => format!(
                    "{}\n",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "files_scanned": scan.files.len(),
                        "test_cases_found": scan.tests.len(),
                        "suppressed_findings": scan.suppressed_findings,
                        "unanalyzed": scan.unanalyzed.iter().map(|(p, r)| serde_json::json!({"file": p, "reason": r})).collect::<Vec<_>>(),
                        "unbound_tags": unbound,
                        "idle_suppressions": idle,
                        "findings": scan.findings
                    }))?
                ),
                ScanFormat::Github => {
                    codeproof::annotations::github(&scan.findings, &scan.unanalyzed)
                }
                ScanFormat::Gitlab => format!(
                    "{}\n",
                    serde_json::to_string_pretty(&codeproof::annotations::gitlab(
                        &scan.findings,
                        &scan.unanalyzed
                    ))?
                ),
                ScanFormat::Markdown => {
                    let mut md = format!(
                        "### CodeProof Static Scan\n\n- **Files Scanned:** {}\n- **Tests Discovered:** {}\n- **Suppressed:** {}\n- **Findings:** {}\n\n",
                        scan.files.len(),
                        scan.tests.len(),
                        scan.suppressed_findings,
                        scan.findings.len()
                    );
                    for (p, r) in &scan.unanalyzed {
                        md.push_str(&format!(
                            "- **INCONCLUSIVE** `{}` — not analysed: {}\n",
                            term::md_inline(p),
                            term::md_text(r)
                        ));
                    }
                    for f in &scan.findings {
                        md.push_str(&format!(
                            "- **{}** `{}:{}` — {}\n",
                            f.severity.label(),
                            term::md_inline(&f.file),
                            f.line,
                            term::md_text(&f.message)
                        ));
                    }
                    md
                }
            };
            emit_output(rendered, output.as_deref())?;
            if let Some(note) = codeproof::analyzer::excluded_sources_note(&root, &scan.config)? {
                note!("note: {}", term::sanitize(&note));
            }
            for note in codeproof::analyzer::unbound_tags_notes(&unbound) {
                note!("note: {note}");
            }
            for note in codeproof::analyzer::idle_markers_notes(&idle) {
                note!("note: {note}");
            }
            let blocking = scan.findings.iter().filter(|f| fail_on.blocks(f.severity));
            if let Some(note) =
                codeproof::analyzer::build_output_note(blocking.map(|f| f.file.as_str()))
            {
                note!("note: {}", term::sanitize(&note));
            }
            if scan.files.is_empty() && scan.unanalyzed.is_empty() {
                note!(
                    "note: no source file in a supported language was found, so this scan checked nothing"
                );
            }
            let has_blocker = scan.findings.iter().any(|f| fail_on.blocks(f.severity));
            Ok(if has_blocker {
                ExitCode::from(1)
            } else if !scan.unanalyzed.is_empty() {
                ExitCode::from(3)
            } else {
                ExitCode::SUCCESS
            })
        }
        Commands::Mutate {
            path,
            config,
            no_impact_scope,
            max_mutants,
            filter,
            diff,
            jobs,
            exec_mode,
            container_image,
            container_runtime,
            no_cache,
            full_suite,
            format,
            output,
        } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let (cfg, resolved_cfg) = CodeProofConfig::load(&root, config.as_deref())?;
            let scan = scan_only(&root, config.as_deref())?;
            let diff_scope = match diff {
                Some(ref base) => {
                    note_base(&root, base);
                    Some(compute_diff_scope(&root, base)?)
                }
                None => None,
            };
            let mode: ExecutionMode = exec_mode.into();
            let eff_img = container_image
                .as_deref()
                .or(cfg.project.container_image.as_deref());
            let policy = resolve_execution_policy(mode, eff_img, container_runtime.as_deref())?;
            let source_tree_hash = compute_source_tree_hash(&scan.files);
            let cfg_digest = compute_config_digest(resolved_cfg.as_deref());
            let dep_digest = compute_dependency_digest(&root);
            let env_fp = build_environment_manifest_with_isolation(
                mode,
                container_runtime.as_deref(),
                eff_img,
            )
            .fingerprint;
            let cache_path = (!no_cache).then(|| codeproof::cache::default_cache_path(&root));

            let mut_opts = MutationOptions {
                filter: filter.as_deref(),
                max_mutants,
                jobs,
                diff_scope: diff_scope.as_ref(),
                cache_path,
                source_tree_hash: Some(&source_tree_hash),
                config_digest: &cfg_digest,
                dependency_digest: &dep_digest,
                env_fingerprint: &env_fp,
                policy,
                runtime_coverage: None,
                execution_graph: None,
                full_suite,
                impact_scope: !no_impact_scope,
            };
            let summary = run_mutation_testing(&root, &cfg, &scan.files, &mut_opts)?;
            let rendered = match format {
                TextFormat::Terminal => render_mutation_terminal(&summary),
                TextFormat::Json => {
                    format!("{}\n", serde_json::to_string_pretty(&summary)?)
                }
                TextFormat::Markdown => {
                    let score = summary
                        .conclusive_score_pct
                        .map(|s| format!("{s:.1}%"))
                        .unwrap_or_else(|| "INCONCLUSIVE".to_string());
                    format!(
                        "### Mutation Summary: `{score}`\n\n- Eligible: {}\n- Tested: {}\n- Killed: {}\n- Survived: {}\n- Timeouts: {}\n- Compile Errors: {}\n- Infra Errors: {}\n",
                        summary.eligible_candidates,
                        summary.tested,
                        summary.killed,
                        summary.survived,
                        summary.timeouts,
                        summary.compile_errors,
                        summary.infra_errors
                    )
                }
            };
            emit_output(rendered, output.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
        Commands::Init { path, force } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let target = root.join("codeproof.toml");
            if target.exists() && !force {
                anyhow::bail!(
                    "{} already exists (pass --force to overwrite)",
                    target.display()
                );
            }
            // Discover against defaults so a broken existing config cannot block --force.
            let mut cfg = CodeProofConfig::default();
            cfg.project.name = root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("my-project")
                .to_string();
            cfg.project.test_command = codeproof::config::detect_test_command(&root);
            let items = discover_requirements(&root, &cfg)?;
            let starter = render_discovered_toml(
                &cfg.project.name,
                cfg.project.test_command.as_deref(),
                &items,
            );
            codeproof::output::write_file(&target, starter)?;
            say!(
                "Created {} ({} requirement(s), test command: {})",
                target.display(),
                items.len(),
                cfg.project
                    .test_command
                    .as_deref()
                    .map_or("none detected".to_string(), codeproof::exec::redact_command)
            );
            say!("Next: tag tests with `@req(ID)`, then run `codeproof verify`.");
            Ok(ExitCode::SUCCESS)
        }
        Commands::Keygen { out_dir } => {
            let (priv_path, pub_path) = generate_ed25519_keypair(&out_dir)?;
            say!("Private key : {}", priv_path.display());
            say!("Public key  : {}", pub_path.display());
            Ok(ExitCode::SUCCESS)
        }
        Commands::CheckProof {
            artifact,
            config,
            verify_key,
            format,
            require_verdict,
            require_signature,
            path,
        } => {
            let artifact_path = artifact.unwrap_or_else(|| path.join(".codeproof/report.json"));
            let check = verify_proof_artifact_with_key(
                &artifact_path,
                &path,
                config.as_deref(),
                verify_key.as_deref(),
            )?;
            match format {
                BasicFormat::Json => {
                    print_json(&check)?;
                }
                _ => {
                    say!(
                        "Project: {}  |  Recorded Verdict: {}",
                        term::sanitize(&check.project_name),
                        check.report_verdict.label()
                    );
                    say!(
                        "Artifact Digest Valid : {} ({})",
                        if check.proof_hash_valid { "YES" } else { "NO" },
                        term::short(&check.actual_proof_hash, 16)
                    );
                    say!(
                        "Source Tree Fresh     : {} ({}; scanned source files only)",
                        if check.source_tree_fresh {
                            "YES"
                        } else {
                            "NO (modified since report)"
                        },
                        term::short(&check.live_source_hash, 16)
                    );
                    say!(
                        "Config Fresh          : {}",
                        if check.config_fresh { "YES" } else { "NO" }
                    );
                    say!(
                        "Dependencies Fresh    : {}",
                        if check.dependencies_fresh {
                            "YES"
                        } else {
                            "NO"
                        }
                    );
                    say!(
                        "Input Tree Fresh      : {}",
                        match check.inputs_fresh {
                            Some(true) => "YES (every non-ignored file, test data included)",
                            Some(false) => "NO (a test input, fixture or config file changed)",
                            None => "UNKNOWN (report predates the input digest; re-run verify)",
                        }
                    );
                    if check.signature_present || check.signature_valid.is_some() {
                        let sig_label = match check.signature_valid {
                            Some(true) => "YES (verified)",
                            Some(false) => "NO (INVALID)",
                            None => "PRESENT (pass --verify-key to verify)",
                        };
                        say!("Ed25519 Signature     : {sig_label}");
                    }
                    say!("Note                  : {}", check.authenticity_note);
                }
            }
            let sig_ok = if require_signature {
                check.signature_valid == Some(true)
            } else {
                check.signature_valid != Some(false)
            };
            let verdict_ok = match require_verdict {
                None => true,
                Some(RequiredVerdict::Pass) => check.report_verdict == Verdict::Pass,
                Some(RequiredVerdict::NotFail) => check.report_verdict != Verdict::Fail,
            };
            if !verdict_ok && !matches!(format, BasicFormat::Json) {
                note!(
                    "codeproof: recorded verdict {} does not meet --require-verdict",
                    check.report_verdict.label()
                );
            }
            if require_signature && !sig_ok && !matches!(format, BasicFormat::Json) {
                note!("codeproof: --require-signature: no valid signature for the given key");
            }
            Ok(
                if check.proof_hash_valid
                    && check.source_tree_fresh
                    && check.config_fresh
                    && check.dependencies_fresh
                    && check.inputs_fresh != Some(false)
                    && sig_ok
                    && verdict_ok
                {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                },
            )
        }
        Commands::Compare {
            baseline,
            current,
            format,
            output,
        } => {
            let base_raw = fs::read_to_string(&baseline)
                .with_context(|| format!("Failed to read baseline {}", baseline.display()))?;
            let curr_raw = fs::read_to_string(&current)
                .with_context(|| format!("Failed to read current {}", current.display()))?;
            let base_rep: VerificationReport = serde_json::from_str(&base_raw)?;
            let curr_rep: VerificationReport = serde_json::from_str(&curr_raw)?;
            // A report edited after it was written must not be diffed as if
            // it were evidence: `check-proof` refuses it, so does `compare`
            // (1.0.0-rc.1 audit).
            for (rep, raw, path) in [
                (&base_rep, &base_raw, &baseline),
                (&curr_rep, &curr_raw, &current),
            ] {
                if let Some(why) = codeproof::schemas::unsigned_part("verification-report", raw)? {
                    anyhow::bail!("{}: {why}", path.display());
                }
                let actual = codeproof::artifact::compute_canonical_proof_hash(rep)?;
                if actual != rep.proof_hash {
                    anyhow::bail!(
                        "{}: proof_hash does not match the report's content (expected {}, found {:?}); \
                         the report was changed after it was written",
                        path.display(),
                        actual,
                        rep.proof_hash
                    );
                }
            }
            let diff = compare_reports(&base_rep, &curr_rep);

            let rendered = match format {
                TextFormat::Json => format!("{}\n", serde_json::to_string_pretty(&diff)?),
                TextFormat::Markdown => render_diff_markdown(&diff),
                TextFormat::Terminal => render_diff_terminal(&diff),
            };
            emit_output(rendered, output.as_deref())?;
            Ok(if diff.has_regressions {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        Commands::Discover {
            path,
            config,
            format,
            write,
            force,
        } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let (cfg, _) = CodeProofConfig::load(&root, config.as_deref())?;
            let items = discover_requirements(&root, &cfg)?;
            let toml_out = render_discovered_toml(
                &cfg.project.name,
                cfg.project.test_command.as_deref(),
                &items,
            );
            if write {
                let target = root.join("codeproof.toml");
                if target.exists() && !force {
                    anyhow::bail!(
                        "{} already exists (pass --force to overwrite)",
                        target.display()
                    );
                }
                codeproof::output::write_file(&target, &toml_out)?;
                say!(
                    "Wrote {} ({} requirement(s))",
                    target.display(),
                    items.len()
                );
            } else {
                match format {
                    DiscoverFormat::Terminal => {
                        print!("{}", term::paint(&render_discovered_terminal(&items)))
                    }
                    DiscoverFormat::Toml => print!("{}", term::paint(&toml_out)),
                    DiscoverFormat::Json => {
                        print_json(&items)?;
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Watch {
            path,
            config,
            interval,
            mutate,
            max_mutants,
            max_cycles,
        } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let mut last_hash = String::new();
            let mut cycle = 0usize;
            let mut last_verdict;
            let sleep_dur = Duration::from_millis(interval.max(100));

            loop {
                let (cfg, _) = CodeProofConfig::load(&root, config.as_deref())?;
                let files = collect_source_files(&root, &cfg)?;
                let current_hash = compute_source_tree_hash(&files);

                if current_hash != last_hash {
                    cycle += 1;
                    last_hash = current_hash;
                    say!(
                        "=== CodeProof Watch Cycle #{cycle} ({}) ===",
                        cfg.project.name
                    );
                    let opts = VerifyOptions {
                        root: root.clone(),
                        config_path: config.clone(),
                        run_tests: true,
                        run_mutation: mutate,
                        max_mutants,
                        mutation_filter: None,
                        diff_ref: None,
                        jobs: 0,
                        use_cache: true,
                        cache_path: None,
                        write_artifact: false,
                        execution_mode: ExecutionMode::TrustedLocal,
                        coverage_path: None,
                        run_contracts: false,
                        contract_base_url: None,
                        allow_remote_contracts: false,
                        sign_key: None,
                        full_suite_mutation: false,
                        container_image: None,
                        container_runtime: None,
                        collect_coverage: false,
                        baseline_report: None,
                        impact_scope: true,
                    };
                    let report = verify_project(&opts)?;
                    last_verdict = report.verdict;
                    print!("{}", term::paint(&render_terminal(&report)));

                    if max_cycles > 0 && cycle >= max_cycles || term::stdout_gone() {
                        break;
                    }
                }

                std::thread::sleep(sleep_dur);
            }

            Ok(verdict_exit_code(last_verdict))
        }
        Commands::Render {
            from,
            format,
            output,
        } => {
            let raw = fs::read_to_string(&from)
                .with_context(|| format!("Failed to read report {}", from.display()))?;
            // A workspace report has its own shape and only a Markdown view.
            if let Ok(ws) = serde_json::from_str::<codeproof::workspace::WorkspaceReport>(&raw) {
                let rendered = match format {
                    // Its members' own reports have a digest, and it has none.
                    OutputFormat::Terminal | OutputFormat::Markdown => format!(
                        "{}\nShown as it is in the file: a workspace report carries no digest, so an edit of it is not noticed. `codeproof check-proof` checks the report of each member.\n",
                        codeproof::workspace::render_workspace(&ws)
                    ),
                    OutputFormat::Json => format!("{}\n", serde_json::to_string_pretty(&ws)?),
                    OutputFormat::Sarif | OutputFormat::Html => anyhow::bail!(
                        "a workspace report renders as terminal, markdown or json only; render each member's own report for SARIF or HTML"
                    ),
                };
                emit_output(rendered, output.as_deref())?;
                return Ok(verdict_exit_code(ws.verdict));
            }
            let report: VerificationReport = serde_json::from_str(&raw)
                .with_context(|| format!("{} is not a CodeProof report", from.display()))?;
            if let Some(why) = codeproof::schemas::unsigned_part("verification-report", &raw)? {
                anyhow::bail!("{}: {why}", from.display());
            }
            if codeproof::artifact::compute_canonical_proof_hash(&report)? != report.proof_hash {
                anyhow::bail!(
                    "{} does not match its own digest: it was edited after it was written, or CodeProof {} wrote it in another form (this is {}); verify again rather than show it",
                    from.display(),
                    codeproof::term::sanitize(&report.tool_version),
                    env!("CARGO_PKG_VERSION")
                );
            }
            // An older one shows the test command as it was. As JSON it stays as
            // its digest says.
            let mut shown = report.clone();
            let gates = shown.threshold_failures.iter_mut();
            let gates = gates.chain(&mut shown.inconclusive_gates);
            for text in gates.chain(shown.test_run.as_mut().map(|r| &mut r.command)) {
                *text = codeproof::exec::redact_command(text);
            }
            let rendered = match format {
                OutputFormat::Terminal => render_terminal(&shown),
                OutputFormat::Json => format!("{}\n", serde_json::to_string_pretty(&report)?),
                OutputFormat::Markdown => render_markdown(&shown),
                OutputFormat::Sarif => format!("{}\n", render_sarif(&shown)?),
                OutputFormat::Html => render_html(&shown),
            };
            emit_output(rendered, output.as_deref())?;
            Ok(verdict_exit_code(report.verdict))
        }
        Commands::Explain { rule } => {
            print!("{}", term::paint(&render_rule_explanation(&rule)?));
            Ok(ExitCode::SUCCESS)
        }
        Commands::Rules {
            format,
            sync_docs,
            check,
        } => run_rules(format, sync_docs.as_deref(), check),
        Commands::Schema {
            name,
            list,
            write,
            check,
        } => run_schema(name.as_deref(), list, write.as_deref(), check),
        Commands::Index { path, format, jobs } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let (config, _) = codeproof::config::CodeProofConfig::load(&root, None)?;
            let report = codeproof::index::index_report(&root, &config, jobs)?;
            match format {
                BasicFormat::Json => print_json(&report)?,
                BasicFormat::Terminal => {
                    print!("{}", term::paint(&codeproof::index::render_index(&report)))
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Impact {
            path,
            base,
            format,
            jobs,
        } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let (config, _) = codeproof::config::CodeProofConfig::load(&root, None)?;
            let report = codeproof::index::impact_report(&root, &config, &base, jobs)?;
            match format {
                BasicFormat::Json => print_json(&report)?,
                BasicFormat::Terminal => {
                    print!("{}", term::paint(&codeproof::index::render_impact(&report)))
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Doctor { path, format } => {
            let root = codeproof::verifier::resolve_project_root(&path)?;
            let report = run_doctor(&root);
            match format {
                BasicFormat::Json => {
                    print_json(&report)?;
                }
                BasicFormat::Terminal => {
                    print!("{}", term::paint(&render_doctor_terminal(&report)))
                }
            }
            Ok(if report.healthy {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
        Commands::Bench {
            perf: true,
            files,
            jobs,
            format,
            output,
            generate,
            ..
        } => {
            if let Some(dir) = generate {
                if dir.exists() {
                    anyhow::bail!("{} already exists", dir.display());
                }
                codeproof::perf::generate_repo(&dir, files)?;
                say!("Wrote {files} files to {}", dir.display());
                return Ok(ExitCode::SUCCESS);
            }
            let report = codeproof::perf::run_perf(files, jobs)?;
            let rendered = match format {
                TextFormat::Json => format!("{}\n", serde_json::to_string_pretty(&report)?),
                TextFormat::Markdown | TextFormat::Terminal => {
                    codeproof::perf::render_perf(&report)
                }
            };
            emit_output(rendered, output.as_deref())?;
            if !report.identical {
                note!("error: the analyses differed between worker counts or with the cache");
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Commands::Bench {
            suite,
            corpus,
            format,
            output,
            check,
            ..
        } => {
            let suite: BenchSuite = suite.into();
            // Only the accuracy and held-out markdown is free of timings;
            // any other output, including the held-out suite over a JSON
            // corpus file, differs on every run, so a check of it could never
            // pass.
            let heldout_dir = corpus.as_deref().is_none_or(|p| p.is_dir());
            let documented = (suite == BenchSuite::Accuracy
                || (suite == BenchSuite::Heldout && heldout_dir))
                && matches!(format, TextFormat::Markdown);
            if check && !documented {
                note!(
                    "error: --check compares a generated document; use it with --suite accuracy, or heldout over a corpus directory, and --format markdown"
                );
                return Ok(ExitCode::from(2));
            }
            let report = run_benchmark_suite(suite, corpus.as_deref())?;
            let rendered = match format {
                TextFormat::Json => format!("{}\n", serde_json::to_string_pretty(&report)?),
                TextFormat::Markdown if suite == BenchSuite::Accuracy => {
                    codeproof::bench::render_accuracy_markdown(&report)
                }
                TextFormat::Markdown if report.heldout.is_some() => {
                    codeproof::bench::render_heldout_markdown(&report)
                }
                TextFormat::Markdown => render_bench_markdown(&report),
                TextFormat::Terminal => render_bench_terminal(&report),
            };
            let mut code = ExitCode::SUCCESS;
            let mut stale = false;
            match (check, output.as_deref()) {
                (true, Some(path)) => {
                    let committed = match std::fs::read_to_string(path) {
                        Ok(text) => text,
                        Err(e) => {
                            note!("error: cannot read {}: {e}", path.display());
                            return Ok(ExitCode::from(1));
                        }
                    };
                    if committed.replace("\r\n", "\n") != rendered {
                        note!(
                            "error: {} is out of date; regenerate it without --check",
                            path.display()
                        );
                        stale = true;
                        code = ExitCode::from(1);
                    }
                }
                _ => emit_output(rendered, output.as_deref())?,
            }
            if let Some(h) = &report.heldout {
                if let Some(why) = &h.reason {
                    note!("INCONCLUSIVE: the held-out suite does not measure: {why}");
                    if !stale {
                        return Ok(ExitCode::from(3));
                    }
                }
                return Ok(code);
            }
            if let Some(why) = report.unusable() {
                note!("error: the bench run is not a measurement: {why}");
                return Ok(ExitCode::from(1));
            }
            if !report.coverage_gaps.is_empty() {
                note!(
                    "error: {} rule(s) or (rule, language) pair(s) are below the minimum case counts:",
                    report.coverage_gaps.len()
                );
                for g in &report.coverage_gaps {
                    note!("  {g}");
                }
                return Ok(ExitCode::from(1));
            }
            Ok(code)
        }
        Commands::Evidence(a) => accept_cli::run_evidence(a),
        Commands::Export { target } => accept_cli::run_export(target),
        Commands::Eval { command } => accept_cli::run_eval(command),
        Commands::Import { source } => accept_cli::run_import(source),
        Commands::Attest { command } => accept_cli::run_attest(command),
        Commands::Remediation(a) => accept_cli::run_remediation(a),
        Commands::Pack { command } => accept_cli::run_pack(command),
        Commands::Audit { command } => accept_cli::run_audit(command),
        Commands::Policy { command } => accept_cli::run_policy(command),
        Commands::Fleet { command } => accept_cli::run_fleet(command),
        Commands::Lsp => {
            let code = codeproof::lsp::serve(std::io::stdin(), std::io::stdout().lock())?;
            Ok(ExitCode::from(code as u8))
        }
        Commands::Remote(a) => accept_cli::run_remote(a),
        Commands::Monitor(a) => accept_cli::run_monitor(a),
        Commands::Golden { command } => accept_cli::run_golden(command),
        Commands::Infra { command } => accept_cli::run_infra(command),
        Commands::Gate(a) => accept_cli::run_gate(a),
        Commands::Approve(a) => accept_cli::run_approve(a),
        Commands::CheckDecision(a) => accept_cli::run_check_decision(a),
        Commands::Seal(a) => accept_cli::run_seal(a),
        Commands::Api(a) => accept_cli::run_api(a),
        Commands::Mcp {
            allow_root,
            allow_exec,
            read_only: _,
        } => {
            let cfg = McpConfig {
                allow_root: allow_root.unwrap_or_else(|| {
                    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                }),
                read_only: !allow_exec,
            };
            mcp::serve_stdio_with_config(&cfg)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn run_rules(format: RulesFormat, sync_docs: Option<&Path>, check: bool) -> Result<ExitCode> {
    use codeproof::rules;
    if let Some(root) = sync_docs {
        let stale = rules::sync_docs(root, check)?;
        if stale.is_empty() {
            say!("Rule documentation matches the registry.");
            return Ok(ExitCode::SUCCESS);
        }
        let names: Vec<String> = stale.iter().map(|p| p.display().to_string()).collect();
        if check {
            note!(
                "Generated from the rule registry but edited or out of date: {}. Run `codeproof rules --sync-docs {}` and edit src/rules.rs, not the generated text.",
                names.join(", "),
                root.display()
            );
            return Ok(ExitCode::from(1));
        }
        say!("Regenerated: {}", names.join(", "));
        return Ok(ExitCode::SUCCESS);
    }
    match format {
        RulesFormat::Json => print_json(&rules::RULES)?,
        RulesFormat::Markdown => print!("{}", rules::render_readme_table()),
        RulesFormat::Terminal => {
            for r in rules::RULES {
                say!(
                    "{:<6} {:<38} {:<9} {:<16} {}",
                    r.id,
                    r.slug,
                    r.severity.label(),
                    r.evidence.label(),
                    r.name
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_schema(
    name: Option<&str>,
    list: bool,
    write: Option<&Path>,
    check: bool,
) -> Result<ExitCode> {
    use codeproof::schemas;
    if let Some(dir) = write {
        let stale = schemas::write_all(dir, check)?;
        if stale.is_empty() {
            say!("Schemas in {} match the artifact types.", dir.display());
            return Ok(ExitCode::SUCCESS);
        }
        if check {
            note!(
                "Schemas in {} differ from the artifact types: {}. Run `codeproof schema --write {}` after a deliberate format change, and record it in CHANGELOG.md.",
                dir.display(),
                stale.join(", "),
                dir.display()
            );
            return Ok(ExitCode::from(1));
        }
        say!("Wrote: {}", stale.join(", "));
        return Ok(ExitCode::SUCCESS);
    }
    match name {
        Some(n) => {
            let Some(a) = schemas::find(n) else {
                let names: Vec<&str> = schemas::artifacts().iter().map(|a| a.name).collect();
                anyhow::bail!("Unknown artifact `{n}`. Known: {}", names.join(", "));
            };
            print_json(&a.schema())?;
        }
        None => {
            let _ = list;
            for a in schemas::artifacts() {
                say!(
                    "{:<20} {:<26} {:<36} {}",
                    a.name,
                    a.version_field,
                    a.current_version,
                    a.title
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
