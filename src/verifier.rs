use crate::analyzer::expected::{self, Failure};
use crate::analyzer::{Over, ScannedFile, analyze_repo};
use crate::artifact::{
    AUTHENTICITY_ED25519_SIGNED, compute_source_tree_hash, seal_report, sign_report_ed25519,
    write_report_artifact,
};
use crate::config::{CodeProofConfig, RequirementSpec};
use crate::contracts::{ContractRunConfig, run_requirement_contracts};
use crate::exec::{
    ContainerIsolationConfig, ContainerRuntime, ExecutionPolicy, redact_command, redact_secrets,
};
use crate::git_diff::{DiffScope, compute_diff_scope};
use crate::language::Language;
use crate::limitations::{NOT_DECLARED, SKIPPED_IN_SOURCE};
use crate::metrics::compute_quality_metrics;
use crate::model::{
    ArtifactManifest, ContractOutcome, ContractResult, EvidenceLevel, EvidenceStatus,
    ExecutionMode, Finding, FindingKind, MutantStatus, MutationSummary, ObservedTests,
    RemediationItem, RequirementCoverageEvidence, RequirementMutationEvidence, RequirementResult,
    RuntimeEvidenceStatus, RuntimeEvidenceSummary, Severity, TestCase, TestRunSummary, Verdict,
    VerificationReport,
};
use crate::mutation::{MutationOptions, run_mutation_testing};
use crate::observed::Observation;
use crate::observed_match::{Runners, Skipped};
use crate::paths::PathExt as _;
use crate::runner::run_command_keeping_workspace;
use crate::runtime::{
    build_execution_graph, collect_runtime_coverage, load_runtime_coverage,
    summarize_requirement_coverage,
};
use anyhow::{Context, Result};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Options controlling a full `codeproof verify` run.
#[derive(Debug, Clone)]
pub struct VerifyOptions {
    pub root: PathBuf,
    pub config_path: Option<PathBuf>,
    pub run_tests: bool,
    pub run_mutation: bool,
    pub max_mutants: usize,
    pub mutation_filter: Option<String>,
    pub diff_ref: Option<String>,
    pub jobs: usize,
    pub use_cache: bool,
    pub cache_path: Option<PathBuf>,
    pub write_artifact: bool,
    pub execution_mode: ExecutionMode,
    pub coverage_path: Option<PathBuf>,
    pub run_contracts: bool,
    pub contract_base_url: Option<String>,
    pub allow_remote_contracts: bool,
    pub sign_key: Option<PathBuf>,
    pub full_suite_mutation: bool,
    /// See [`MutationOptions::impact_scope`].
    pub impact_scope: bool,
    pub container_image: Option<String>,
    pub container_runtime: Option<String>,
    pub collect_coverage: bool,
    pub baseline_report: Option<PathBuf>,
}

impl VerifyOptions {
    pub fn for_path(root: PathBuf) -> Self {
        Self {
            root,
            config_path: None,
            run_tests: true,
            run_mutation: false,
            max_mutants: 25,
            mutation_filter: None,
            diff_ref: None,
            jobs: 0,
            use_cache: true,
            cache_path: None,
            write_artifact: true,
            execution_mode: ExecutionMode::TrustedLocal,
            coverage_path: None,
            run_contracts: false,
            contract_base_url: None,
            allow_remote_contracts: false,
            sign_key: None,
            full_suite_mutation: false,
            impact_scope: true,
            container_image: None,
            container_runtime: None,
            collect_coverage: false,
            baseline_report: None,
        }
    }
}

/// Builds an `ExecutionPolicy` honoring container isolation flags when `mode == ExecutionMode::Isolated`.
pub fn resolve_execution_policy(
    mode: ExecutionMode,
    container_image: Option<&str>,
    container_runtime: Option<&str>,
) -> Result<ExecutionPolicy> {
    match mode {
        ExecutionMode::StaticOnly => Ok(ExecutionPolicy::static_only()),
        ExecutionMode::TrustedLocal => Ok(ExecutionPolicy::trusted_local()),
        ExecutionMode::Brokered => Ok(ExecutionPolicy::brokered(
            crate::broker_exec::BrokerConfig::from_env(),
        )),
        ExecutionMode::Isolated => match container_image {
            Some(img) => {
                let mut cfg = ContainerIsolationConfig::for_image(img);
                if let Some(rt) = container_runtime {
                    cfg.runtime = Some(ContainerRuntime::parse(rt)?);
                }
                // Fail before any work starts if repository-supplied values are unsafe.
                cfg.validate()?;
                Ok(ExecutionPolicy::isolated_with_container(cfg))
            }
            None => Ok(ExecutionPolicy::isolated()),
        },
    }
}

/// Resolves a user-supplied project path, refusing paths that do not exist or
/// are not directories. A typo in CI must be an error, never a vacuous PASS.
pub fn resolve_project_root(path: &Path) -> Result<PathBuf> {
    let root = path
        .canonical()
        .with_context(|| format!("Project path {} does not exist", path.display()))?;
    if !root.is_dir() {
        anyhow::bail!("Project path {} is not a directory", path.display());
    }
    Ok(root)
}

/// Executes the end-to-end CodeProof verification pipeline with strict evidence semantics.
pub fn verify_project(opts: &VerifyOptions) -> Result<VerificationReport> {
    let root = resolve_project_root(&opts.root)?;
    let _asked = crate::observed_match::ask_once(Some(&root));
    let (config, resolved_config_path) = CodeProofConfig::load(&root, opts.config_path.as_deref())?;
    if let Some(ws) = &config.workspace {
        anyhow::bail!(
            "{} is a workspace: what is verified are its members, each by its own codeproof.toml ({}). Verify one of them, or run `codeproof verify` here",
            root.display(),
            crate::term::sanitize(&ws.members.join(", "))
        );
    }
    let (scanned_files, analyses) = {
        let mut span = crate::telemetry::span("verify.analyze");
        let r = analyze_repo(&root, &config)?;
        span.attr("codeproof.files", r.0.len() as u64);
        r
    };
    crate::deadline::check()?;
    let unanalyzed = unanalyzed_files(&analyses);

    let suppressed_findings: usize = analyses.iter().map(|a| a.suppressed_findings).sum();
    let suppressing = lines_of(&analyses, |a| &a.suppressing_lines);
    let mut findings: Vec<Finding> = analyses
        .iter()
        .flat_map(|a| a.findings.clone())
        .map(sanitize_finding)
        .collect();
    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });

    let mut tests: Vec<TestCase> = analyses.iter().flat_map(|a| a.tests.clone()).collect();
    let unwaited = lines_of(&analyses, |a| &a.unwaited);
    let unread_handlers = lines_of(&analyses, |a| &a.unread_handlers);
    let by_keyword = lines_of(&analyses, |a| &a.by_keyword);
    let unsure_output = lines_of(&analyses, |a| &a.unsure_output);
    let unread_checks = lines_of(&analyses, |a| &a.unread_checks);
    let only_debug = lines_of(&analyses, |a| &a.only_debug);
    let dir_of = |file: &str| Path::new(file).parent().map(Path::to_path_buf);
    let main_of =
        |a: &crate::model::FileAnalysis| Some((dir_of(&a.path)?, (a.path.clone(), a.unsure_main?)));
    let unsure_mains = analyses.iter().filter_map(main_of).collect();
    let of = |a: &crate::model::FileAnalysis| {
        let of = a
            .rebound
            .iter()
            .map(|(at, by)| ((a.path.clone(), *at), *by));
        of.collect::<Vec<_>>()
    };
    let rebound = analyses.iter().flat_map(of).collect();
    let given = (analyses.iter().filter(|a| !a.given.is_empty()))
        .map(|a| (a.path.clone(), a.given.clone()))
        .collect();
    let of = |a: &crate::model::FileAnalysis| {
        let all = a.split_checks.clone().into_iter();
        all.map(|(at, two)| ((a.path.clone(), at), two))
            .collect::<Vec<_>>()
    };
    let split_checks = analyses.iter().flat_map(of).collect();
    let of = |a: &crate::model::FileAnalysis| {
        let tags = a.loose_tags.clone().into_iter();
        tags.map(|t| (a.path.clone(), t)).collect::<Vec<_>>()
    };
    let mut loose: Vec<_> = analyses.iter().flat_map(of).collect();
    let declared_tests = crate::analyzer::declared_test_modules(&scanned_files);
    let prod_files: Vec<String> = scanned_files
        .iter()
        .filter(|f| {
            !Language::is_test_file(Path::new(&f.rel_path)) && !declared_tests.contains(&f.rel_path)
        })
        .map(|f| f.rel_path.clone())
        .collect();

    let diff_scope = match opts.diff_ref {
        Some(ref base) => Some(compute_diff_scope(&root, base)?),
        None => None,
    };

    let effective_mode =
        if !opts.run_tests && !opts.run_mutation && !opts.run_contracts && !opts.collect_coverage {
            ExecutionMode::StaticOnly
        } else {
            opts.execution_mode
        };
    let effective_image = opts
        .container_image
        .as_deref()
        .or(config.project.container_image.as_deref());
    let mut policy = resolve_execution_policy(
        effective_mode,
        effective_image,
        opts.container_runtime.as_deref(),
    )?;
    if let Some(secs) = config.project.test_timeout_secs {
        policy.timeout = std::time::Duration::from_secs(secs);
    }

    // Taken before the tests run, so it describes the inputs the evidence
    // was produced from.
    let inputs = crate::artifact::InputsBefore::read(&root).ok();
    let edits = crate::artifact::EditsBefore::read(&root, resolved_config_path.as_deref());
    let ignored = opts
        .run_tests
        .then(|| crate::analyzer::ignored_sources_note(&root, &config));
    let test_run = if opts.run_tests {
        let _span = crate::telemetry::span("verify.tests");
        run_baseline_tests(&root, &config, &policy)?
    } else {
        None
    };
    let (mut test_run, expected_failures) = test_run.unzip();
    crate::deadline::check()?;

    if let Some(obs) = test_run.as_ref().and_then(|t| t.observed_tests.as_ref()) {
        let command = config.project.test_command.as_deref();
        crate::observed_match::let_ignored_run(&root, command, obs, &mut tests, &mut findings);
    }

    let runtime_status = classify_runtime_status(test_run.as_ref());
    let outcome = match &mut test_run {
        Some(run) if runtime_status == RuntimeEvidenceStatus::Passed => {
            crate::run_outcome::judge_summary(run)
        }
        _ => crate::run_outcome::Outcome::default(),
    };
    let source_tree_hash = compute_source_tree_hash(&scanned_files);
    let container_rt_label = policy
        .isolation
        .as_ref()
        .and_then(|c| c.runtime.map(|r| r.label().to_string()))
        .or_else(|| opts.container_runtime.clone());
    let container_img_label = policy.isolation.as_ref().map(|c| c.image.clone());
    let mut manifest = crate::artifact::manifest_without_edits(
        &root,
        resolved_config_path.as_deref(),
        &source_tree_hash,
        effective_mode,
        container_rt_label.as_deref(),
        container_img_label.as_deref(),
    );
    manifest.input_tree_digest = inputs.map(|i| i.digest(&root, &config.project.results));
    let moved = edits.add_to(&mut manifest, &root, resolved_config_path.as_deref());

    let mut unmeasured = Vec::new();
    let loaded_coverage = if let Some(ref p) = opts.coverage_path {
        Some(load_runtime_coverage(&root, p)?)
    } else if opts.collect_coverage {
        let mut loaded = collect_runtime_coverage(&root, &config, &tests, &policy)?;
        // Coverage in which no test ran is none: a requirement that has to
        // have it does not get it.
        let summary = &mut loaded.summary;
        if summary.source_format == "node_v8_per_test" && summary.files.is_empty() {
            unmeasured.append(&mut summary.limitations);
        }
        unmeasured.is_empty().then_some(loaded)
    } else {
        None
    };
    let runtime_evidence = loaded_coverage.as_ref().map(|lc| lc.summary.clone());
    let per_test_edges = loaded_coverage
        .as_ref()
        .map(|lc| lc.per_test_edges.as_slice())
        .unwrap_or(&[]);

    if let Some(ref rt) = runtime_evidence {
        collect_runtime_coverage_findings(&config.requirements, &prod_files, rt, &mut findings);
    }

    let baseline_report: Option<VerificationReport> = match opts.baseline_report {
        Some(ref path) => {
            let raw = std::fs::read_to_string(path).map_err(|e| {
                anyhow::anyhow!("Failed to read baseline report {}: {e}", path.display())
            })?;
            let parsed: VerificationReport = serde_json::from_str(&raw).map_err(|e| {
                anyhow::anyhow!("Invalid baseline report JSON {}: {e}", path.display())
            })?;
            Some(parsed)
        }
        None => None,
    };

    if let Some(ref diff) = diff_scope {
        collect_diff_invalidation_findings(
            &config.requirements,
            &prod_files,
            diff,
            runtime_status,
            runtime_evidence.as_ref(),
            baseline_report.as_ref(),
            &source_tree_hash,
            &mut findings,
        );
    }

    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });

    let execution_graph = Some(build_execution_graph(
        &config.requirements,
        &tests,
        &prod_files,
        runtime_evidence.as_ref(),
        per_test_edges,
    ));

    let mutation = if opts.run_mutation
        && runtime_status == RuntimeEvidenceStatus::Passed
        && outcome.failed.is_none()
        && config.project.test_command.is_some()
    {
        let resolved_cache = if opts.use_cache {
            opts.cache_path.clone().or_else(|| {
                opts.write_artifact
                    .then(|| crate::cache::default_cache_path(&root))
            })
        } else {
            None
        };
        let mut_opts = MutationOptions {
            filter: opts.mutation_filter.as_deref(),
            max_mutants: opts.max_mutants,
            jobs: opts.jobs,
            diff_scope: diff_scope.as_ref(),
            cache_path: resolved_cache,
            source_tree_hash: Some(&source_tree_hash),
            config_digest: &manifest.config_digest,
            dependency_digest: &manifest.dependency_digest,
            env_fingerprint: &manifest.environment.fingerprint,
            policy: policy.clone(),
            runtime_coverage: runtime_evidence.as_ref(),
            execution_graph: execution_graph.as_ref(),
            full_suite: opts.full_suite_mutation,
            impact_scope: opts.impact_scope,
        };
        let _span = crate::telemetry::span("verify.mutation");
        Some(run_mutation_testing(
            &root,
            &config,
            &scanned_files,
            &mut_opts,
        )?)
    } else {
        None
    };
    crate::deadline::check()?;

    let quality_metrics = Some(compute_quality_metrics(&scanned_files, &tests, 10));

    let contract_cfg = ContractRunConfig {
        enabled: opts.run_contracts,
        root: root.clone(),
        policy: policy.clone(),
        base_url: opts
            .contract_base_url
            .clone()
            .or_else(|| config.contract_config.base_url.clone()),
        // Both the operator flag and the repository config must allow remote
        // targets: a repository config alone can never widen network reach.
        allow_remote: opts.allow_remote_contracts && config.contract_config.allow_remote,
        default_timeout_ms: config.contract_config.default_timeout_ms,
    };
    let contract_results = {
        let _span = crate::telemetry::span("verify.contracts");
        run_requirement_contracts(&config.contracts, &policy, &contract_cfg)
    };
    crate::deadline::check()?;

    let skips = test_run
        .as_ref()
        .filter(|t| t.observed_tests.is_none())
        .map(|t| &t.skips);
    let focuses = crate::analyzer::subtest_tags(&scanned_files, &tests, &config);
    let command = config.project.test_command.as_deref();
    let runners = Runners::read(&root, command, &tests);
    let can_skip = |s| {
        let (files, focuses) = (&scanned_files, &focuses);
        let mut can =
            crate::observed_match::CanSkip::read(s, &root, command, files, &tests, focuses);
        let runs = test_run.as_ref().map(|t| &t.failures.started.runs[..]);
        can.of_runs(command.unwrap_or_default(), runs.unwrap_or_default());
        can
    };
    let also = test_run
        .as_ref()
        .filter(|t| t.observed_tests.is_some())
        .map(|t| {
            let s = &t.skips;
            let any = !(s.ran.is_empty() && s.reported.is_empty() && s.listed.is_none());
            (s, if any { can_skip(s) } else { Default::default() })
        });
    let failed = test_run
        .as_ref()
        .filter(|_| outcome.failed.is_some())
        .map(|t| crate::observed_match::named_as_failed(&root, command, &t.skips, &tests, &focuses))
        .unwrap_or_default();
    let expected = expected::Expected::read(
        &scanned_files,
        &tests,
        expected_failures.unwrap_or_default(),
    );
    if let Some(observed) = test_run.as_ref().and_then(|t| t.observed_tests.as_ref()) {
        let sources = (&scanned_files[..], &tests[..]);
        without_seen(&mut loose, &root, command, observed, sources, &focuses);
    }
    let requirements = evaluate_requirements(
        &config.requirements,
        &tests,
        &prod_files,
        &findings,
        mutation.as_ref(),
        runtime_evidence.as_ref(),
        &contract_results,
        runtime_status,
        test_run.as_ref().and_then(|t| t.observed_tests.as_ref()),
        &Beside {
            cut: test_run.as_ref().is_some_and(|t| t.output_truncated),
            filtered: test_run
                .as_ref()
                .filter(|t| t.observed_tests.is_none())
                .map(crate::run_outcome::left_out)
                .unwrap_or_default(),
            can_skip: skips.map(can_skip).unwrap_or_default(),
            runners,
            listed: also.as_ref().map_or_else(Vec::new, |(s, _)| {
                crate::observed_match::listed_beside(&root, command, s, &tests, &focuses)
            }),
            hides_go: test_run.as_ref().is_some_and(|t| {
                use crate::{exit_path::Fate, run_outcome::By};
                let runs = t.failures.started.runs.iter().filter(|r| r.by == By::Go);
                // A converter writes all of a single run to the results.
                let mut read = t.observed_tests.iter().flat_map(|o| &o.formats);
                let is_read = read.any(|f| crate::results_import::is_file_format(f));
                let is_read = is_read && runs.clone().count() == 1;
                !is_read && runs.clone().any(|r| r.is_away() && r.fate != Fate::Own)
            }),
            also,
            failed,
            expected,
            dead_patterns: dead_patterns(&root, &config.requirements, &scanned_files, MAX_IGNORED),
            dead_names: crate::dead_names::dead_names(
                &root,
                &config.requirements,
                &tests,
                &scanned_files,
                test_run.as_ref(),
            ),
            left_out: left_out(&root, &config)?,
            unwaited,
            unread_handlers,
            by_keyword,
            unsure_output,
            rebound,
            split_checks,
            given,
            unread_checks,
            only_debug,
            unsure_mains,
            unasserted: test_run
                .as_ref()
                .filter(|r| r.failures.unasserted.python)
                .map(|_| by_plain_assert(&root, &analyses))
                .unwrap_or_default(),
            no_debug_asserts: test_run.as_ref().is_some_and(|r| {
                r.failures
                    .unasserted
                    .has_no_debug_assertions(&r.command, &root)
            }),
            loose,
            focuses,
            skips,
            root: &root,
            outcome: &outcome,
        },
        config.thresholds.min_evidence_level,
        config.project.test_command.as_deref(),
    );
    // The results are matched by now: the report needs no names in full, and
    // nothing is judged by the command any more.
    if let Some(run) = test_run.as_mut() {
        run.command = redact_command(&run.command);
        if let Some(observed) = &mut run.observed_tests {
            observed.redact();
        }
    }

    let (threshold_failures, inconclusive_gates) = evaluate_thresholds(
        &config,
        &findings,
        &requirements,
        runtime_status,
        test_run.as_ref(),
        mutation.as_ref(),
        &contract_results,
    );

    let mut inconclusive_gates = inconclusive_gates;
    inconclusive_gates.extend(outcome.gate());
    for (path, reason) in &unanalyzed {
        inconclusive_gates.push(format!(
            "{}: not analysed: {reason}",
            crate::term::sanitize(path)
        ));
    }
    // No evidence is not a pass: an empty tree or a suite with nothing to map
    // must surface as INCONCLUSIVE rather than green.
    if scanned_files.is_empty() {
        inconclusive_gates.push(
            "No supported source files found under the project path; there is nothing to verify"
                .to_string(),
        );
    } else if tests.is_empty() {
        inconclusive_gates.push("No tests discovered; there is no evidence to verify".to_string());
    } else if config.requirements.is_empty() {
        // A mutant that was killed shows that what ran looks at the code.
        let a_test_was_seen = (test_run.as_ref()).is_some_and(|t| t.failures.seen.a_test)
            || mutation.as_ref().is_some_and(|m| m.killed > 0);
        // Whoever has the tests left out asks for what the source shows.
        let asked = opts.run_tests && opts.execution_mode != ExecutionMode::StaticOnly;
        inconclusive_gates.extend(match &test_run {
            None if asked => Some(no_run_gate(resolved_config_path.is_some())),
            Some(_) if runtime_status == RuntimeEvidenceStatus::Passed && !a_test_was_seen => {
                Some(NO_TEST_SEEN.to_string())
            }
            _ => None,
        });
    }

    let verdict = if !threshold_failures.is_empty() {
        Verdict::Fail
    } else if !inconclusive_gates.is_empty() {
        Verdict::Inconclusive
    } else {
        Verdict::Pass
    };

    let trust_score =
        compute_trust_score(&findings, &requirements, runtime_status, mutation.as_ref());

    let mut limitations = build_report_limitations(
        &manifest,
        runtime_status,
        mutation.as_ref(),
        runtime_evidence.as_ref(),
    );
    limitations.extend(unmeasured);
    limitations.extend(outcome.notes());
    limitations.extend(config.small_percentages());
    limitations.extend(
        crate::contracts::notes(&config, &contract_cfg)
            .iter()
            .map(|n| crate::term::sanitize(&redact_secrets(n))),
    );
    limitations.extend(crate::analyzer::excluded_sources_note(&root, &config)?);
    limitations.extend(ignored.flatten());
    limitations.extend(moved);
    limitations.extend(crate::analyzer::build_output_note(
        findings.iter().map(|f| f.file.as_str()),
    ));
    if let crate::git::Tracked::Unknown(why) = crate::git::tracked_files(&root) {
        limitations.push(format!(
            "git could not list the files it tracks ({why}): the input tree digest does not cover data files an ignore pattern matches."
        ));
    }
    let git_commit = manifest.git_commit.clone();
    if git_commit.is_none() {
        limitations.push(no_commit_note(&root));
    } else if let Some((top, _)) = crate::git::top_and_prefix(&root)
        && let Ok(absent) = crate::git::not_checked_out(&top)
        && let Some(first) = absent.first()
    {
        limitations.push(format!(
            "A sparse checkout leaves out {} file(s) that the commit has (first: {}): the tests ran without them, and nothing here is about them.",
            absent.len(),
            crate::term::sanitize(first)
        ));
    }

    limitations.extend(test_run.as_ref().and_then(partly_refused));

    let mut report = VerificationReport {
        schema_version: crate::model::REPORT_SCHEMA_VERSION.to_string(),
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        generated_at: jiff::Timestamp::now(),
        project_name: config.project.name.clone(),
        root_path: root.display().to_string(),
        git_commit,
        diff_base: opts.diff_ref.clone(),
        source_tree_hash,
        proof_hash: String::new(),
        signature: None,
        verdict,
        trust_score,
        files_scanned: scanned_files.len(),
        test_cases_found: tests.len(),
        suppressed_findings,
        suppressing,
        manifest,
        test_run,
        findings,
        requirements,
        mutation,
        quality_metrics,
        runtime_evidence,
        execution_graph,
        contract_results,
        threshold_failures,
        inconclusive_gates,
        limitations,
    };

    redact_test_names(&mut report.requirements, report.execution_graph.as_mut());
    if let Some(ref key_path) = opts.sign_key {
        sign_report_ed25519(&mut report, key_path)?;
    } else {
        seal_report(&mut report)?;
    }
    if opts.write_artifact {
        let _ = write_report_artifact(&root, &report)?;
    }

    Ok(report)
}

/// Why a run that exited 0 is no evidence where no requirement says what it is
/// a run of. Converted evidence knows the gate by it.
pub(crate) const NO_TEST_SEEN: &str = "No test was seen to run: the test command exited 0, and neither its output nor a results file shows a test that ran. Let it print a summary (for example `3 passed`), name its results file in `[project] results`, or map the tests to `[[requirements]]`";

/// Whether a report has that gate, for one who says how its run ended.
pub(crate) fn saw_no_test(report: &VerificationReport) -> bool {
    report.inconclusive_gates.iter().any(|g| g == NO_TEST_SEEN)
}

fn no_run_gate(has_config: bool) -> String {
    let why = match has_config {
        true => "`codeproof.toml` sets no `test_command`",
        false => "there is no `codeproof.toml` here",
    };
    format!(
        "No test was run: {why}, and no test runner was recognised. Set `[project] test_command`, or use `codeproof scan` or `--skip-tests` to look at the source alone"
    )
}

pub(crate) fn sanitize_finding(mut finding: Finding) -> Finding {
    finding.snippet = crate::term::neutralize(&strip_escapes(&redact_secrets(&finding.snippet)));
    finding.message = crate::term::sanitize(&redact_secrets(&finding.message));
    // The title of a test can hold what it is about.
    finding.symbol = redact_secrets(&finding.symbol);
    finding
}

/// Leaves the credentials out that stand in the titles of tests. Done last:
/// until then the names are matched in full.
fn redact_test_names(
    requirements: &mut [RequirementResult],
    graph: Option<&mut crate::model::ExecutionGraph>,
) {
    let of_requirements = requirements.iter_mut().flat_map(|r| {
        let texts = r.matched_tests.iter_mut().chain(&mut r.reasons);
        texts.chain(&mut r.limitations)
    });
    let of_graph = graph
        .into_iter()
        .flat_map(|g| g.edges.iter_mut().map(|e| &mut e.test_name));
    for text in of_requirements.chain(of_graph) {
        *text = redact_secrets(text);
    }
}

/// Repository text carries no colour of ours: drop the ESC of any sequence
/// so even SGR cannot be smuggled in, then neutralize the rest.
fn strip_escapes(s: &str) -> String {
    s.replace('\u{1b}', "\\u{1b}")
}

fn classify_runtime_status(test_run: Option<&TestRunSummary>) -> RuntimeEvidenceStatus {
    match test_run {
        None => RuntimeEvidenceStatus::NotExecuted,
        Some(tr) if tr.timed_out => RuntimeEvidenceStatus::TimedOut,
        Some(tr) if !tr.passed => RuntimeEvidenceStatus::Failed,
        Some(tr) if tr.zero_tests_detected => RuntimeEvidenceStatus::ZeroTests,
        Some(_) => RuntimeEvidenceStatus::Passed,
    }
}

/// Output of an AST-only static integrity and test-quality scan.
#[derive(Debug, Clone)]
pub struct ScanResult {
    pub config: CodeProofConfig,
    pub files: Vec<ScannedFile>,
    pub findings: Vec<Finding>,
    pub tests: Vec<TestCase>,
    pub suppressed_findings: usize,
    /// The files and lines of the comments that suppressed them.
    pub suppressing: BTreeSet<(String, usize)>,
    /// Files that could not be analysed, with the reason (never silently clean).
    pub unanalyzed: Vec<(String, String)>,
}

/// The results files of a run that are not used, or not in full, where others
/// are: without these a gate names them.
fn partly_refused(run: &crate::model::TestRunSummary) -> Option<String> {
    const SHOWN: usize = 5;
    let formats = &run.observed_tests.as_ref()?.formats;
    let refused = &run.refused_results;
    let mut files = formats.iter();
    if refused.is_empty() || !files.any(|f| crate::results_import::is_file_format(f)) {
        return None;
    }
    let shown: Vec<String> = refused
        .iter()
        .take(SHOWN)
        .map(|r| crate::term::sanitize(r))
        .collect();
    let more = match refused.len().saturating_sub(SHOWN) {
        0 => String::new(),
        n => format!("; and {n} more"),
    };
    Some(format!(
        "Results that were not read: {}{more}.",
        shown.join("; ")
    ))
}

/// Files the analyzers refused, as `(path, reason)`.
pub fn unanalyzed_files(analyses: &[crate::model::FileAnalysis]) -> Vec<(String, String)> {
    analyses
        .iter()
        .filter_map(|a| a.unanalyzed.clone().map(|r| (a.path.clone(), r)))
        .collect()
}

/// The same of a report, whose gates name them.
pub fn unanalyzed_of(report: &VerificationReport) -> Vec<(String, String)> {
    let gates = report.inconclusive_gates.iter();
    gates
        .filter_map(|g| g.split_once(": not analysed: "))
        .map(|(file, why)| (file.to_string(), why.to_string()))
        .collect()
}

/// The files and lines that the analyses note as `which` tells.
fn lines_of(
    analyses: &[crate::model::FileAnalysis],
    which: impl Fn(&crate::model::FileAnalysis) -> &[usize],
) -> BTreeSet<(String, usize)> {
    analyses
        .iter()
        .flat_map(|a| which(a).iter().map(|l| (a.path.clone(), *l)))
        .collect()
}

/// The first of `all`, and how many more there are.
fn first_of(all: &[String]) -> String {
    const SHOWN: usize = 20;
    let more = match all.len().saturating_sub(SHOWN) {
        0 => String::new(),
        n => format!(", and {n} more"),
    };
    format!("{}{more}", all[..all.len().min(SHOWN)].join(", "))
}

/// Takes the tags out of `loose` that stand over a call with a title which a
/// result shows as passed, as that of a test in this place. One over a suite
/// that is not read as one stays; where the results name tests and none of
/// those in it passed, it is judged like a call that did not.
fn without_seen(
    loose: &mut Vec<(String, crate::analyzer::LooseTag)>,
    root: &Path,
    command: Option<&str>,
    observed: &ObservedTests,
    (files, tests): (&[ScannedFile], &[TestCase]),
    focuses: &[crate::analyzer::subtests::Focus],
) {
    fn titled(tag: &crate::analyzer::LooseTag) -> Option<&crate::analyzer::TitledCall> {
        match &tag.over {
            Over::Call(call) => Some(call),
            _ => None,
        }
    }
    let is_suite = |t: &crate::analyzer::LooseTag| matches!(t.over, Over::Suite(..));
    let calls: Vec<_> = loose.iter().filter_map(|(_, t)| titled(t)).collect();
    if calls.is_empty() && !loose.iter().any(|(_, t)| is_suite(t)) {
        return;
    }
    let of_calls = loose.iter().filter(|(_, t)| titled(t).is_some());
    let own: Vec<TestCase> = of_calls
        .zip(&calls)
        .map(|((file, tag), call)| TestCase {
            name: call.title.clone(),
            file: file.clone(),
            line: tag.line,
            end_line: tag.line,
            assertions: 0,
            skipped: false,
            requirement_ids: Vec::new(),
            kind: Default::default(),
            reported_as: Vec::new(),
            scope: call.suites.clone(),
            titles: Vec::new(),
            only_stand_ins: false,
        })
        .collect();
    let mut all = own.clone();
    all.dedup();
    all.extend(tests.iter().cloned());
    let matches =
        crate::observed_match::match_results_about(Some(root), command, observed, &all, focuses);
    let of = |t: &TestCase| matches.of(t) == Observation::Passed;
    let seen = own.iter().zip(&calls);
    let seen: Vec<_> = seen.map(|(t, call)| (t, *call, of(t))).collect();
    let titles = calls.iter().map(|c| &*c.title).collect();
    let every = crate::analyzer::calls_titled(files, tests, &titles);
    let passed =
        crate::observed_match::calls_that_passed(root, command, observed, &seen, &every, tests);
    let mut passed = passed.into_iter();
    loose.retain(|(_, t)| titled(t).is_none() || passed.next() == Some(false));
    let mut ran: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    if loose.iter().any(|(_, t)| is_suite(t)) {
        for t in tests.iter().filter(|t| of(t)) {
            ran.entry(&t.file).or_default().insert(t.line);
        }
    }
    // Those of which no test is seen to have passed.
    let mut left = Vec::new();
    for (i, (file, t)) in loose.iter().enumerate() {
        if let Over::Suite(call, from, to) = &t.over
            && crate::observed_match::names_tests(observed, file)
            && !(ran.get(file.as_str())).is_some_and(|of| of.range(from..=to).next().is_some())
        {
            left.push((i, file.clone(), call.clone(), *from..=*to));
        }
    }
    if left.is_empty() {
        return;
    }
    // Two of them can have a test of one title each. The results say which one
    // it is in, but its own suites do not: a wrapper's is none of them.
    let titles = left.iter().map(|(_, _, call, _)| &*call.title).collect();
    let (placed, texts) = crate::analyzer::with_all_suites(files, tests, &titles);
    let matches = crate::observed_match::reading(texts, || {
        crate::observed_match::match_results_about(Some(root), command, observed, &placed, focuses)
    });
    let mut ran: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for t in &placed {
        if matches.of(t) == Observation::Passed {
            ran.entry(&t.file).or_default().insert(t.line);
        }
    }
    let of = left.iter().map(|(_, f, call, _)| (&**f, &*call.title));
    let of = of.collect();
    let ruby = crate::observed_match::ruby_tests_that_passed(observed, &placed, tests, &of);
    left.retain(|(_, file, _, rows)| {
        let is_in = |t: &&TestCase| t.file == *file && rows.contains(&t.line);
        let of = ran.get(file.as_str());
        !(of.is_some_and(|of| of.range(rows.clone()).next().is_some())
            || ruby.iter().any(|of| of.iter().all(is_in)))
    });
    for (i, _, call, _) in left {
        loose[i].1.over = Over::Call(call);
    }
}

/// Runs AST-only static integrity & test-quality scanning without executing repository commands.
pub fn scan_only(root: &Path, config_path: Option<&Path>) -> Result<ScanResult> {
    let root = resolve_project_root(root)?;
    let (config, _) = CodeProofConfig::load(&root, config_path)?;
    let (files, analyses) = {
        let mut span = crate::telemetry::span("scan.analyze");
        let r = analyze_repo(&root, &config)?;
        span.attr("codeproof.files", r.0.len() as u64);
        r
    };
    crate::deadline::check()?;
    let unanalyzed = unanalyzed_files(&analyses);
    let suppressed_findings: usize = analyses.iter().map(|a| a.suppressed_findings).sum();
    let suppressing = lines_of(&analyses, |a| &a.suppressing_lines);
    let mut findings: Vec<Finding> = analyses
        .iter()
        .flat_map(|a| a.findings.clone())
        .map(sanitize_finding)
        .collect();
    findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    let tests: Vec<TestCase> = analyses.into_iter().flat_map(|a| a.tests).collect();
    Ok(ScanResult {
        config,
        files,
        findings,
        tests,
        suppressed_findings,
        suppressing,
        unanalyzed,
    })
}

/// Generates prioritized, machine-actionable remediation items from a `VerificationReport`.
pub fn suggest_remediations(report: &VerificationReport) -> Vec<RemediationItem> {
    let mut items = Vec::new();

    if let Some(ref tr) = report.test_run {
        if !tr.passed {
            items.push(RemediationItem {
                priority: 1,
                category: "baseline_tests".to_string(),
                file: None,
                line: None,
                requirement_id: None,
                title: format!("Fix failing baseline test suite `{}`", tr.command),
                action: "Resolve failing unit/integration tests before running verification gates."
                    .to_string(),
            });
        } else if tr.zero_tests_detected {
            items.push(RemediationItem {
                priority: 1,
                category: "zero_tests".to_string(),
                file: None,
                line: None,
                requirement_id: None,
                title: "Test suite executed 0 tests".to_string(),
                action: "Ensure the configured test command actually runs tests instead of exiting 0 with no tests."
                    .to_string(),
            });
        }
    }

    for (file, why) in unanalyzed_of(report) {
        items.push(RemediationItem {
            priority: 1,
            category: "unanalyzed".to_string(),
            title: format!("{file} is not analysed"),
            action: format!("Nothing is known of its tests and code: {why}"),
            file: Some(file),
            line: None,
            requirement_id: None,
        });
    }

    for f in &report.findings {
        let priority = match f.severity {
            Severity::Critical => 1,
            Severity::High => 2,
            Severity::Medium => 3,
            Severity::Low => 4,
        };
        items.push(RemediationItem {
            priority,
            category: f.kind.slug().to_string(),
            file: Some(f.file.clone()),
            line: Some(f.line),
            requirement_id: None,
            title: format!("{}: {}", f.kind.label(), f.symbol),
            action: format!("{} (at {}:{})", f.kind.remediation(), f.file, f.line),
        });
    }

    for req in &report.requirements {
        if matches!(
            req.status,
            EvidenceStatus::NotTested | EvidenceStatus::Inconclusive
        ) {
            items.push(RemediationItem {
                priority: 2,
                category: "missing_evidence".to_string(),
                file: None,
                line: None,
                requirement_id: Some(req.id.clone()),
                title: format!(
                    "Collect runtime verification evidence for {} ({})",
                    req.id, req.title
                ),
                action: req.reasons.join("; "),
            });
        }
    }

    if let Some(ref mut_summary) = report.mutation {
        for r in mut_summary
            .results
            .iter()
            .filter(|r| r.status == MutantStatus::Survived)
        {
            items.push(RemediationItem {
                priority: 3,
                category: "surviving_mutant".to_string(),
                file: Some(r.mutant.file.clone()),
                line: Some(r.mutant.line),
                requirement_id: None,
                title: format!(
                    "Kill surviving mutant `{}` -> `{}`",
                    r.mutant.original, r.mutant.replacement
                ),
                action: format!(
                    "Add a boundary/behavioral test covering `{}` at {}:{} ({}).",
                    r.mutant.operator, r.mutant.file, r.mutant.line, r.mutant.description
                ),
            });
        }
    }

    items.sort_by_key(|item| item.priority);
    items
}

fn run_baseline_tests(
    root: &Path,
    config: &CodeProofConfig,
    policy: &ExecutionPolicy,
) -> Result<Option<(TestRunSummary, expected::Run)>> {
    let Some(ref cmd) = config.project.test_command else {
        return Ok(None);
    };
    policy.ensure_can_execute()?;
    let there = crate::results_import::before(root, &config.project.results);
    let started = std::time::SystemTime::now();
    // Isolated and brokered modes run on a copy of the tree: results files are read
    // from the copy, as that is where the run wrote them.
    let (exec, workspace) = run_command_keeping_workspace(cmd, root, policy, None, &[])?;
    let [stdout, stderr] = exec.output();
    // Whether the console says that a test ran, whatever the results files do.
    let on_console = crate::zero_tests::said(Some(root), stdout, stderr).some_ran();
    let expected = expected::Run::read(stdout, stderr);
    let mut summary = exec.into_summary_in(cmd, Some(root), workspace.is_some());
    let results_root = workspace.as_ref().map_or(root, |w| w.path());
    let in_project = |text: String| match &workspace {
        Some(w) => crate::runner::in_project(text, w.path(), policy, root, false),
        None => text,
    };
    let imported = crate::results_import::import_of_copy(
        results_root,
        &config.project.results,
        started,
        &there,
        in_project,
    );
    // A results file knows better than what the console says of the run. And
    // files without one test that ran say that none did, unless the console
    // knows of others (1.0.0-rc.6 audit: they passed without a requirement).
    let names_one = |o: &crate::model::ObservedTests| {
        // Those with a file of their own are not among the names.
        let placed = o.located.iter().any(|r| r.outcome != "ignored");
        placed || !(o.passed.is_empty() && o.failed.is_empty())
    };
    let names_any = |o: &Option<crate::model::ObservedTests>| o.as_ref().is_some_and(names_one);
    let in_files = names_any(&imported.observed) || imported.says_some_passed;
    let seen = &mut summary.failures.seen;
    seen.a_test |= in_files || names_any(&summary.observed_tests);
    if let Some(o) = &imported.observed {
        // Tests that are planned are written down like those that ran.
        if in_files && !seen.only_plans {
            summary.zero_tests_detected = false;
        } else if o.complete && summary.passed && !on_console && !names_any(&summary.observed_tests)
        {
            summary.zero_tests_detected = true;
        }
    }
    // The list of Node's runner can be in the file that it wrote.
    let failures = &mut summary.failures;
    let is_open = summary.passed && failures.ended.is_none();
    if let Some(o) = imported.observed.as_ref().filter(|_| is_open) {
        let alone = o.located.iter().filter(|r| r.suites.is_empty());
        let alone = alone.filter(|r| r.outcome == "passed").map(|r| &r.name);
        let names = o.passed.iter().chain(alone);
        let names = names.filter(|n| crate::zero_tests::NODE_FILE.is_match(n));
        let texts = crate::node_run::all_texts(&[cmd], &failures.started);
        failures.ended = crate::node_run::ended(root, &texts, &names.cloned().collect());
    }
    let has_results = imported.observed.is_some() && summary.failures.started.programs <= 1;
    summary.observed_tests =
        crate::results_import::merge(summary.observed_tests.take(), imported.observed);
    summary.refused_results = imported.refused;
    // What a build tool did not run again counts against a test only.
    if summary.passed && !summary.failures.cached.is_empty() {
        let cached = std::mem::take(&mut summary.failures.cached);
        let (mut kept, notes) =
            crate::not_again::results(results_root, cached, started, has_results);
        if let Some(kept) = &mut kept {
            kept.hints.only_against = summary.observed_tests.is_none();
        }
        summary.observed_tests = crate::results_import::merge(summary.observed_tests.take(), kept);
        summary.failures.not_again = notes;
    }
    Ok(Some((summary, expected)))
}

fn path_matches_spec(file_path: &str, pattern: &str) -> bool {
    crate::matcher::path_matches(file_path, pattern)
}

fn test_matches_spec(tc: &TestCase, spec: &RequirementSpec) -> bool {
    crate::matcher::test_matches(tc, spec)
}

fn collect_runtime_coverage_findings(
    specs: &[RequirementSpec],
    prod_files: &[String],
    runtime: &RuntimeEvidenceSummary,
    findings: &mut Vec<Finding>,
) {
    let mut emitted_unexec = BTreeSet::new();
    let mut emitted_branch = BTreeSet::new();

    for spec in specs {
        let matched_prod: Vec<String> = prod_files
            .iter()
            .filter(|f| spec.files.iter().any(|pat| path_matches_spec(f, pat)))
            .cloned()
            .collect();
        if matched_prod.is_empty() {
            continue;
        }
        let cov = summarize_requirement_coverage(spec, &matched_prod, runtime);
        for unexec in &cov.unexecuted_files {
            if emitted_unexec.insert((spec.id.clone(), unexec.clone())) {
                findings.push(Finding {
                    kind: FindingKind::RequirementCodeNeverExecuted,
                    severity: Severity::High,
                    confidence: crate::model::Confidence::High,
                    file: unexec.clone(),
                    line: 1,
                    column: 1,
                    symbol: spec.id.clone(),
                    message: format!(
                        "Requirement {} mapped production file `{}` had 0 executed lines in runtime coverage",
                        spec.id, unexec
                    ),
                    snippet: format!("0 lines executed at runtime for requirement {}", spec.id),
                });
            }
        }

        if let Some(min_branch) = spec.evidence.min_branch_coverage
            && cov.branch_coverage_pct.is_some_and(|pct| pct < min_branch)
        {
            for (file, line) in &cov.missed_branch_lines {
                if emitted_branch.insert((spec.id.clone(), file.clone())) {
                    findings.push(Finding {
                        kind: FindingKind::CriticalBranchNotExercised,
                        severity: Severity::Medium,
                        confidence: crate::model::Confidence::High,
                        file: file.clone(),
                        line: (*line).max(1),
                        column: 1,
                        symbol: spec.id.clone(),
                        message: format!(
                            "Requirement {} branch coverage ({:.1}%) is below minimum {:.1}% (uncovered branch at {}:{})",
                            spec.id,
                            cov.branch_coverage_pct.unwrap_or(0.0),
                            min_branch,
                            file,
                            line
                        ),
                        snippet: format!("Uncovered runtime branch in {} at line {}", file, line),
                    });
                }
            }
        }
    }
}

/// The tests of Python that check only by `assert`: `self.assertEqual`,
/// `pytest.raises` and `raise AssertionError` are no such statement.
fn by_plain_assert(
    root: &Path,
    analyses: &[crate::model::FileAnalysis],
) -> BTreeSet<(String, usize)> {
    let mut out = BTreeSet::new();
    for a in analyses.iter().filter(|a| a.language == Language::Python) {
        let text = crate::earlier::read_text(&root.join(&a.path), 4 << 20).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let others = |l: &&str| {
            let code = l.split('#').next().unwrap_or_default();
            let ways = [".assert", "raises(", "raise ", "fail("];
            ways.iter().any(|w| code.contains(w))
        };
        let own = |t: &TestCase| lines.get(t.line.saturating_sub(1)..t.end_line.min(lines.len()));
        let plain = |t: &&TestCase| !own(t).unwrap_or_default().iter().any(others);
        let plain = a.tests.iter().filter(plain);
        out.extend(plain.map(|t| (t.file.clone(), t.line)));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_diff_invalidation_findings(
    specs: &[RequirementSpec],
    prod_files: &[String],
    diff: &DiffScope,
    runtime_status: RuntimeEvidenceStatus,
    runtime_evidence: Option<&RuntimeEvidenceSummary>,
    baseline_report: Option<&VerificationReport>,
    live_source_hash: &str,
    findings: &mut Vec<Finding>,
) {
    let mut emitted: BTreeSet<(String, String)> = BTreeSet::new();

    for spec in specs {
        let changed_mapped: Vec<&String> = prod_files
            .iter()
            .filter(|f| {
                spec.files.iter().any(|pat| path_matches_spec(f, pat)) && diff.touches_file(f)
            })
            .collect();
        if changed_mapped.is_empty() {
            continue;
        }

        let baseline_note = baseline_report
            .filter(|base| base.source_tree_hash != live_source_hash)
            .and_then(|base| {
                base.requirements
                    .iter()
                    .find(|r| r.id == spec.id && r.status == EvidenceStatus::Verified)
            })
            .map(|_| "; baseline Verified claim is now stale")
            .unwrap_or("");

        if runtime_status != RuntimeEvidenceStatus::Passed {
            let file = changed_mapped[0];
            let anchor_line = diff
                .changed_lines
                .get(file.as_str())
                .and_then(|r| r.first().map(|(s, _)| *s))
                .unwrap_or(1)
                .max(1);
            if emitted.insert((spec.id.clone(), file.clone())) {
                findings.push(Finding {
                    kind: FindingKind::StaleRequirementEvidence,
                    severity: Severity::High,
                    confidence: crate::model::Confidence::High,
                    file: file.clone(),
                    line: anchor_line,
                    column: 1,
                    symbol: spec.id.clone(),
                    message: format!(
                        "Requirement {} mapped production file `{}` changed relative to `{}` while runtime test execution status is {}{}",
                        spec.id,
                        file,
                        diff.base_ref,
                        runtime_status.label(),
                        baseline_note
                    ),
                    snippet: format!(
                        "Changed relative to {} without passing test execution ({})",
                        diff.base_ref,
                        runtime_status.label()
                    ),
                });
            }
            continue;
        }

        if let Some(rt) = runtime_evidence {
            for file in changed_mapped {
                let first_changed_line = diff
                    .changed_lines
                    .get(file.as_str())
                    .and_then(|r| r.first().map(|(s, _)| *s))
                    .unwrap_or(1)
                    .max(1);

                match rt.files.iter().find(|fc| fc.file == *file) {
                    None => {
                        if emitted.insert((spec.id.clone(), file.clone())) {
                            findings.push(Finding {
                                kind: FindingKind::StaleRequirementEvidence,
                                severity: Severity::High,
                                confidence: crate::model::Confidence::High,
                                file: file.clone(),
                                line: first_changed_line,
                                column: 1,
                                symbol: spec.id.clone(),
                                message: format!(
                                    "Requirement {} mapped production file `{}` changed relative to `{}` and has no runtime coverage record{}",
                                    spec.id, file, diff.base_ref, baseline_note
                                ),
                                snippet: format!("Changed file {} omitted from runtime coverage", file),
                            });
                        }
                    }
                    Some(fc) => {
                        let any_changed_exec = fc
                            .executed_lines
                            .iter()
                            .any(|&ln| diff.touches_line(file, ln));
                        let first_uncovered_changed = fc
                            .missed_lines
                            .iter()
                            .copied()
                            .find(|&ln| diff.touches_line(file, ln));
                        if fc.lines_executed == 0
                            || (first_uncovered_changed.is_some() && !any_changed_exec)
                        {
                            let line = first_uncovered_changed.unwrap_or(first_changed_line).max(1);
                            if emitted.insert((spec.id.clone(), file.clone())) {
                                findings.push(Finding {
                                    kind: FindingKind::StaleRequirementEvidence,
                                    severity: Severity::High,
                                    confidence: crate::model::Confidence::High,
                                    file: file.clone(),
                                    line,
                                    column: 1,
                                    symbol: spec.id.clone(),
                                    message: format!(
                                        "Requirement {} changed line {} in `{}` (relative to `{}`) was not executed in runtime coverage{}",
                                        spec.id, line, file, diff.base_ref, baseline_note
                                    ),
                                    snippet: format!("Changed line {line} missed in runtime coverage"),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The patterns in the `files` of requirements that match nothing there is,
/// scanned or not (a schema, a template), nor what git ignores (generated
/// code); and of each, whether it was looked for to the end.
fn dead_patterns(
    root: &Path,
    specs: &[RequirementSpec],
    scanned: &[ScannedFile],
    max_ignored: usize,
) -> BTreeMap<String, bool> {
    let mut dead: BTreeSet<String> = specs.iter().flat_map(|s| s.files.clone()).collect();
    dead.retain(|p| !scanned.iter().any(|f| path_matches_spec(&f.rel_path, p)));
    if !dead.is_empty() {
        let files = crate::artifact::project_files(root).unwrap_or_default();
        let files: Vec<String> = files.iter().map(|f| crate::paths::to_slash(f)).collect();
        dead.retain(|p| !files.iter().any(|f| path_matches_spec(f, p)));
    }
    let mut left = max_ignored;
    let looked_for = dead.into_iter().filter_map(|p| {
        let there = matches_on_disk(root, &p, &mut left);
        (!there).then_some((p, left > 0))
    });
    looked_for.collect()
}

/// The source files that the project's own `exclude` leaves out.
fn left_out(root: &Path, config: &CodeProofConfig) -> Result<Vec<String>> {
    if config.project.exclude == crate::config::default_excludes()
        || config.requirements.iter().all(|r| r.files.is_empty())
    {
        return Ok(Vec::new());
    }
    let excludes = crate::analyzer::build_exclude_globset(&config.project.exclude)?;
    let files = crate::artifact::project_files(root).unwrap_or_default();
    let mut files: Vec<String> = (files.iter())
        .filter(|f| crate::language::Language::from_path(f).is_some())
        .map(|f| crate::paths::to_slash(f))
        .filter(|f| excludes.is_match(f))
        .collect();
    files.sort();
    Ok(files)
}

/// How many entries are looked at, in all, for a pattern that nothing git
/// knows matches: a package directory can hold any number.
const MAX_IGNORED: usize = 200_000;

/// Whether a file below `root` matches `pattern`, ignored or not. It is looked
/// for in the directory that the pattern names before its first wildcard.
fn matches_on_disk(root: &Path, pattern: &str, left: &mut usize) -> bool {
    let is_plain = |c: &std::path::Component<'_>| {
        matches!(c, std::path::Component::Normal(n)
            if !n.to_string_lossy().contains(['*', '?', '[', '{']))
    };
    let pattern = pattern.trim_start_matches("./");
    let path = Path::new(pattern);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c.as_os_str().to_str(), Some(".." | ".git")))
    {
        return false;
    }
    let from: PathBuf = path.components().take_while(is_plain).collect();
    let walker = ignore::WalkBuilder::new(root.join(from))
        .standard_filters(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walker.flatten() {
        let Some(fewer) = left.checked_sub(1) else {
            return false;
        };
        *left = fewer;
        let is_file = entry.file_type().is_some_and(|t| !t.is_dir());
        if is_file
            && let Ok(rel) = entry.path().strip_prefix(root)
            && path_matches_spec(&crate::paths::to_slash(rel), pattern)
        {
            return true;
        }
    }
    false
}

/// What is known of the tests beside their results.
struct Beside<'a> {
    /// A part of the runner's output is left out.
    cut: bool,
    /// The tags that are about subtests.
    focuses: Vec<crate::analyzer::subtests::Focus>,
    /// The skips of an output that names no tests.
    skips: Option<&'a crate::model::RunSkips>,
    /// How many tests such a run left out by a filter, by their languages.
    filtered: Vec<crate::run_outcome::LeftOut>,
    can_skip: crate::observed_match::CanSkip,
    /// The tests that are expected to fail.
    expected: expected::Expected,
    /// The patterns in `files` that no file of the project matches.
    dead_patterns: BTreeMap<String, bool>,
    /// The same of the entries in `tests`.
    dead_names: crate::dead_names::DeadNames,
    /// See [`left_out`].
    left_out: Vec<String>,
    /// The tests that check only in tasks nothing visibly waits for.
    unwaited: BTreeSet<(String, usize)>,
    unread_handlers: BTreeSet<(String, usize)>,
    by_keyword: BTreeSet<(String, usize)>,
    unsure_output: BTreeSet<(String, usize)>,
    /// The tests that may not be what runs under their name, and the line that
    /// may give it another meaning.
    rebound: BTreeMap<(String, usize), usize>,
    /// The tests that check something only if one of two definitions is meant,
    /// and the two.
    split_checks: BTreeMap<(String, usize), String>,
    /// The functions that a caught failure is given to, by file.
    given: BTreeMap<String, Vec<(usize, String)>>,
    unread_checks: BTreeSet<(String, usize)>,
    /// The tests that check only by `debug_assert`.
    only_debug: BTreeSet<(String, usize)>,
    /// By the directory of a Go package: its `TestMain`, if that may let a
    /// failure pass.
    unsure_mains: BTreeMap<PathBuf, (String, usize)>,
    /// The tests of Python whose assertions the run leaves out, and whether it
    /// does so with `debug_assert` in Rust.
    unasserted: BTreeSet<(String, usize)>,
    no_debug_asserts: bool,
    /// The tags that bind to no test, by their files.
    loose: Vec<(String, crate::analyzer::LooseTag)>,
    root: &'a Path,
    /// What a run that exited 0 says of failures.
    outcome: &'a crate::run_outcome::Outcome,
    /// What the command starts.
    runners: Runners,
    /// The command can exit 0 although a run of Go in it failed.
    hides_go: bool,
    /// What the run says in other forms beside the results that name each
    /// test, and those of its lines that credit a test.
    also: Option<(&'a crate::model::RunSkips, crate::observed_match::CanSkip)>,
    /// What runs beside list as passed: see [`crate::observed_match::listed_beside`].
    listed: Vec<crate::observed_match::Matches>,
    /// The tests that some run names as failed, though all of it exited 0.
    failed: BTreeSet<(String, usize, String)>,
}

impl Beside<'_> {
    /// Whether a run beside the one that names its tests says that `test`
    /// passed: `unittest -v` after `pytest -v`.
    fn is_shown_too(&self, tests: &[TestCase], test: &TestCase, spec: &RequirementSpec) -> bool {
        self.outcome.failed.is_none()
            && self.also.as_ref().is_some_and(|(_, can)| {
                crate::observed_match::is_shown(can, &self.focuses, tests, test, spec)
            })
    }

    /// Whether `test`, which no result of the project names, can have run all
    /// the same: in a runner whose output does not name each test, or outside
    /// of the project, where a pass has its name.
    fn is_unlisted(
        &self,
        (obs, matches): (&ObservedTests, &crate::observed_match::Matches),
        tests: &[TestCase],
        test: &TestCase,
        spec: &RequirementSpec,
    ) -> bool {
        let beside = |s| {
            let listed = &self.listed;
            crate::observed_match::is_unlisted(obs, (s, listed), &self.runners, test, spec)
                && !matches!(
                    self.skipped_beside(tests, test, spec),
                    Some(Skipped::Named(_))
                )
        };
        obs.complete
            && (matches.is_nameless(test) || self.also.as_ref().is_some_and(|(s, _)| beside(s)))
    }

    /// See [`crate::observed_match::skipped_beside`].
    fn skipped_beside(
        &self,
        tests: &[TestCase],
        test: &TestCase,
        spec: &RequirementSpec,
    ) -> Option<Skipped> {
        let (skips, can) = self.also.as_ref()?;
        crate::observed_match::skipped_beside((skips, can), tests, &self.focuses, test, spec)
    }

    fn is_failed(&self, t: &TestCase) -> bool {
        !self.failed.is_empty() && (self.failed).contains(&(t.file.clone(), t.line, t.name.clone()))
    }
}

/// The line of the test that each finding with the name of a test is about:
/// of the tests of a file with that name, the one that holds the finding, or
/// else the next below, whose decorator it is on.
fn tests_of_findings(tests: &[TestCase], findings: &[Finding]) -> Vec<Option<usize>> {
    let mut named: HashMap<(&str, &str), BTreeMap<usize, usize>> = HashMap::new();
    for t in tests {
        let of = named.entry((&t.file, &t.name)).or_default();
        of.insert(t.line, t.end_line.max(t.line));
    }
    let of = |f: &Finding| {
        let tests = named.get(&(f.file.as_str(), f.symbol.as_str()))?;
        let above = tests.range(..=f.line).next_back();
        let holds = above.filter(|(_, end)| f.line <= **end);
        holds
            .or_else(|| tests.range(f.line..).next())
            .map(|(line, _)| *line)
    };
    findings.iter().map(of).collect()
}

#[allow(clippy::too_many_arguments)]
fn evaluate_requirements(
    specs: &[RequirementSpec],
    tests: &[TestCase],
    prod_files: &[String],
    findings: &[Finding],
    mutation: Option<&MutationSummary>,
    runtime_cov: Option<&RuntimeEvidenceSummary>,
    contract_results: &[ContractResult],
    runtime_status: RuntimeEvidenceStatus,
    observed: Option<&ObservedTests>,
    beside: &Beside<'_>,
    min_level: Option<EvidenceLevel>,
    command: Option<&str>,
) -> Vec<RequirementResult> {
    let matches = observed.map(|o| {
        crate::observed_match::match_results_about(
            Some(beside.root),
            command,
            o,
            tests,
            &beside.focuses,
        )
    });
    let observed = observed.zip(matches.as_ref());
    let about = tests_of_findings(tests, findings);
    specs
        .iter()
        .map(|spec| {
            evaluate_single_requirement(
                spec,
                tests,
                prod_files,
                (findings, &about),
                mutation,
                runtime_cov,
                contract_results,
                runtime_status,
                observed,
                beside,
                min_level,
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn evaluate_single_requirement(
    spec: &RequirementSpec,
    tests: &[TestCase],
    prod_files: &[String],
    (findings, about): (&[Finding], &[Option<usize>]),
    mutation: Option<&MutationSummary>,
    runtime_cov: Option<&RuntimeEvidenceSummary>,
    contract_results: &[ContractResult],
    runtime_status: RuntimeEvidenceStatus,
    observed: Option<(&ObservedTests, &crate::observed_match::Matches)>,
    beside: &Beside<'_>,
    global_min_level: Option<EvidenceLevel>,
) -> RequirementResult {
    let matched: Vec<&TestCase> = tests
        .iter()
        .filter(|tc| test_matches_spec(tc, spec))
        .collect();

    let matched_names: Vec<String> = matched.iter().map(|t| t.name.clone()).collect();
    let active_tests: Vec<&&TestCase> = matched.iter().filter(|t| !t.skipped).collect();
    let total_assertions: usize = active_tests.iter().map(|t| t.assertions).sum();

    let related_findings: Vec<&Finding> = findings
        .iter()
        .zip(about)
        .filter(|(f, about)| {
            let in_req_file = spec.files.iter().any(|pat| path_matches_spec(&f.file, pat));
            let in_matched_test = matched.iter().any(|t| {
                let end = if t.end_line >= t.line {
                    t.end_line
                } else {
                    t.line
                };
                let named = f.symbol == t.name && about.is_none_or(|line| line == t.line);
                t.file == f.file && (named || (f.line >= t.line && f.line <= end))
            });
            in_req_file || in_matched_test
        })
        .map(|(f, _)| f)
        .collect();

    let mapped_mutants: Vec<_> = mutation
        .map(|m| {
            m.results
                .iter()
                .filter(|r| {
                    spec.files.is_empty()
                        || spec
                            .files
                            .iter()
                            .any(|pat| path_matches_spec(&r.mutant.file, pat))
                })
                .collect()
        })
        .unwrap_or_default();

    let killed_mutants = mapped_mutants
        .iter()
        .filter(|r| r.status == MutantStatus::Killed)
        .count();
    let surviving_mutants = mapped_mutants
        .iter()
        .filter(|r| r.status == MutantStatus::Survived)
        .count();
    let timeout_mutants = mapped_mutants
        .iter()
        .filter(|r| r.status == MutantStatus::Timeout)
        .count();
    let compile_error_mutants = mapped_mutants
        .iter()
        .filter(|r| r.status == MutantStatus::CompileError)
        .count();
    let infra_error_mutants = mapped_mutants
        .iter()
        .filter(|r| r.status == MutantStatus::InfraError)
        .count();
    let conclusive_mutants = killed_mutants + surviving_mutants;
    let inconclusive_mutants = timeout_mutants + compile_error_mutants + infra_error_mutants;

    let mutation_evidence = mutation.map(|_| {
        let tested = mapped_mutants.len();
        RequirementMutationEvidence {
            candidates: tested,
            tested,
            killed: killed_mutants,
            survived: surviving_mutants,
            timeouts: timeout_mutants,
            compile_errors: compile_error_mutants,
            infra_errors: infra_error_mutants,
            conclusive_score_pct: if conclusive_mutants > 0 {
                Some((killed_mutants as f64 / conclusive_mutants as f64) * 100.0)
            } else {
                None
            },
            conclusive_rate_pct: if tested > 0 {
                Some((conclusive_mutants as f64 / tested as f64) * 100.0)
            } else {
                None
            },
        }
    });

    let matched_prod_files: Vec<String> = prod_files
        .iter()
        .filter(|f| spec.files.iter().any(|pat| path_matches_spec(f, pat)))
        .cloned()
        .collect();
    let coverage_evidence: Option<RequirementCoverageEvidence> =
        runtime_cov.map(|rt| summarize_requirement_coverage(spec, &matched_prod_files, rt));

    let req_contracts: Vec<ContractResult> = contract_results
        .iter()
        .filter(|c| c.requirement_id.eq_ignore_ascii_case(&spec.id))
        .cloned()
        .collect();

    let mut reasons = Vec::new();
    let mut limitations = Vec::new();
    if coverage_evidence.is_none() {
        limitations.push(
            "Traceability links tests via @req tags and pattern matching; it does not prove semantic coverage without runtime instrumentation."
                .to_string(),
        );
    } else if let Some(rt) = runtime_cov {
        limitations.extend(rt.limitations.clone());
    }

    let mut hard_failed = false;
    let mut force_inconclusive = false;
    let mut force_not_tested = false;
    let mut force_weak = false;

    if related_findings.iter().any(|f| {
        matches!(
            f.kind,
            FindingKind::PlaceholderImpl | FindingKind::HardcodedSecret
        )
    }) {
        reasons.push("Mapped source files contain blocker integrity findings".to_string());
        hard_failed = true;
    } else if related_findings
        .iter()
        .any(|f| f.kind == FindingKind::StaleRequirementEvidence)
    {
        reasons.push(
            "Requirement evidence invalidated by changed production code (CP014)".to_string(),
        );
        hard_failed = true;
    } else if matched.is_empty() {
        reasons.push("No tests matched this requirement".to_string());
        force_not_tested = true;
    } else if active_tests.is_empty() {
        reasons.push("All mapped tests are skipped".to_string());
        hard_failed = true;
    } else if total_assertions < spec.min_assertions {
        reasons.push(format!(
            "Only {total_assertions} non-tautological assertion(s) found (required >= {})",
            spec.min_assertions
        ));
        hard_failed = true;
    } else if runtime_status == RuntimeEvidenceStatus::Failed {
        reasons.push("Test suite failed during verification".to_string());
        hard_failed = true;
    } else if runtime_status == RuntimeEvidenceStatus::NotExecuted {
        reasons
            .push("Runtime tests were not executed (--skip-tests or no test_command)".to_string());
        force_not_tested = true;
    } else if matches!(
        runtime_status,
        RuntimeEvidenceStatus::TimedOut | RuntimeEvidenceStatus::ZeroTests
    ) {
        reasons.push(format!(
            "Runtime test execution was inconclusive ({})",
            runtime_status.label()
        ));
        force_inconclusive = true;
    }

    // Without the files, what is found in them is found for no requirement: a
    // rename made a pass of a failure (1.0.0-rc.8 audit).
    let dead: Vec<String> = spec
        .files
        .iter()
        .filter_map(|p| Some((p, beside.dead_patterns.get(p)?)))
        .map(|(p, to_the_end)| match to_the_end {
            true => format!("`{p}`"),
            false => format!(
                "`{p}` (of what git ignores, not all was looked at: begin it with the directory)"
            ),
        })
        .collect();
    if !dead.is_empty() && dead.len() == spec.files.len() {
        if !hard_failed && !force_not_tested {
            reasons.push(format!(
                "`files` of this requirement matches no file of the project, so nothing found in its code counts here: {}. Name the files as they are called now, or leave `files` out",
                dead.join(", ")
            ));
            force_inconclusive = true;
        }
    } else if !dead.is_empty() {
        limitations.push(format!(
            "In `files` of this requirement, nothing in the project matches {}: name the files as they are called now.",
            dead.join(", ")
        ));
    }
    // `src/**` beside an excluded `src/vendor` is meant so: what counts is a
    // file that is named itself, or a pattern of which nothing is left.
    let missed: Vec<&String> = (spec.files.iter())
        .filter(|p| {
            let itself = |f: &String| f.as_str() == p.trim_start_matches("./");
            beside.left_out.iter().any(itself)
                || !prod_files.iter().any(|f| path_matches_spec(f, p))
        })
        .collect();
    let of_it = |f: &&String| missed.iter().any(|p| path_matches_spec(f, p));
    let mut left_out = beside.left_out.iter().filter(of_it);
    if let Some(first) = left_out.next() {
        limitations.push(format!(
            "`[project].exclude` leaves out {} source file(s) that `files` of this requirement names, so nothing in them was looked at (first: `{first}`): take them out of `exclude`, or out of `files`.",
            left_out.count() + 1
        ));
    }

    // Set once each mapped test has been observed passing by name.
    let mut per_test_confirmed = false;

    // A green suite only proves that *something* passed. Each mapped test must
    // itself be observed running; a test that was never compiled or collected
    // (e.g. a Rust file without its `mod` line) is not evidence.
    if !hard_failed
        && !force_not_tested
        && !force_inconclusive
        && runtime_status == RuntimeEvidenceStatus::Passed
    {
        // A test that failed as it was expected to shows the contrary.
        let at = |t: &TestCase| format!("{} ({}:{})", t.name, t.file, t.line);
        let (mut as_expected, mut perhaps_not, mut unclear_which) =
            (Vec::new(), Vec::new(), Vec::new());
        let mut in_subtest = Vec::new();
        // JUnit XML calls such a test skipped if one of its subtests failed.
        // Beside the names that pytest prints, it can be about other tests.
        let by_junit =
            observed.is_some_and(|(obs, _)| obs.formats.iter().all(|f| f == "junit-xml"));
        for t in &active_tests {
            match beside.expected.of(t, observed.is_some(), by_junit) {
                Some(Failure::Failed) => as_expected.push(at(t)),
                Some(Failure::Unclear) => unclear_which.push(at(t)),
                Some(Failure::Perhaps) => perhaps_not.push(at(t)),
                Some(Failure::InSubtest) => in_subtest.push(at(t)),
                None => {}
            }
        }
        if let Some((_, matches)) = observed {
            as_expected.extend(
                active_tests
                    .iter()
                    .filter(|t| beside.expected.is_marked(t))
                    .filter(|t| matches.for_requirement(t, spec).0 == Observation::Ignored)
                    .map(|t| at(t))
                    .filter(|t| !as_expected.contains(t))
                    .collect::<Vec<_>>(),
            );
        }
        if !perhaps_not.is_empty() {
            limitations.push(format!(
                "These mapped test(s) may have failed as expected (by a mark under a condition, by a hook, or in a subtest), and the run does not tell whether they did: {}. Use a verbose reporter (pytest -v) or JUnit XML to see it.",
                perhaps_not.join(", ")
            ));
        }
        if !as_expected.is_empty() {
            reasons.push(format!(
                "Mapped test(s) that are expected to fail, and did, are no evidence for the requirement: {}. Fix what they test and take the mark away, or map a test that passes",
                as_expected.join(", ")
            ));
            force_not_tested = true;
        } else if !in_subtest.is_empty() {
            reasons.push(format!(
                "Mapped test(s) that are expected to fail passed, but a subtest in them can have failed as expected, and pytest does not always say so: {}. Run all of pytest with -v and without `verbosity_subtests = 0`, or let it write JUnit XML for `[project] results`, or map a test without the mark",
                in_subtest.join(", ")
            ));
            force_inconclusive = true;
        } else if !unclear_which.is_empty() {
            reasons.push(format!(
                "Tests failed as they were expected to, and the runner's output does not tell whether these mapped test(s) are among them: {}. Use one that names each test (pytest -v, JUnit XML in `[project] results`, or the spec reporter of Node)",
                unclear_which.join(", ")
            ));
            force_inconclusive = true;
        }
        // Those that the results cannot name.
        let mut unlisted: Vec<&TestCase> = Vec::new();
        // If one failed, and nobody would know, the others do not speak for it.
        let beside_others = match beside.hides_go || beside.outcome.failed.is_some() {
            true => Vec::new(),
            false => go_beside_others(
                &active_tests,
                observed.map(|(_, m)| m),
                |t| crate::observed_match::unchecked_subtests(&beside.focuses, tests, t, spec),
                spec,
            ),
        };
        let is_beside = |t: &TestCase| beside_others.iter().any(|(of, _)| std::ptr::eq(*of, t));
        match observed {
            _ if force_not_tested || force_inconclusive => {}
            Some((obs, matches)) => {
                per_test_confirmed = true;
                let mut failed = Vec::new();
                let mut missing = Vec::new();
                // The test itself can have run: its subtest did not.
                let mut parts = Vec::new();
                let mut unclear = Vec::new();
                let mut doubtful = Vec::new();
                let again = active_tests.iter().filter(|t| matches.is_flaky(t));
                let again: Vec<&str> = again.map(|t| t.name.as_str()).collect();
                if !again.is_empty() {
                    limitations.push(format!(
                        "These mapped test(s) failed first and passed when the runner ran them again: {}.",
                        again.join(", ")
                    ));
                }
                for t in &active_tests {
                    let (said, why) = matches.for_requirement(t, spec);
                    if said != Observation::Failed && is_beside(t) {
                        continue;
                    }
                    match said {
                        _ if beside.is_failed(t) && !matches.is_flaky(t) => {
                            failed.push(t.name.clone());
                        }
                        Observation::Passed => {}
                        Observation::NotObserved
                            if why.is_none() && beside.is_shown_too(tests, t, spec) => {}
                        Observation::NotObserved
                            if why.is_none()
                                && beside.is_unlisted((obs, matches), tests, t, spec) =>
                        {
                            unlisted.push(t);
                        }
                        Observation::NotObserved if obs.hints.only_against => unlisted.push(t),
                        Observation::Failed => failed.push(t.name.clone()),
                        Observation::Ambiguous => {
                            let at = format!("{} ({}:{})", t.name, t.file, t.line);
                            match why {
                                Some(why) => doubtful.push(format!("{at}: {why}")),
                                None => unclear.push(at),
                            }
                        }
                        Observation::Ignored | Observation::NotObserved => match why {
                            Some(why) => parts.push(format!("{} ({why})", t.name)),
                            None => missing.push(t.name.clone()),
                        },
                    }
                }
                if [&failed, &missing, &parts, &unclear, &doubtful]
                    .iter()
                    .any(|l| !l.is_empty())
                {
                    per_test_confirmed = false;
                }
                if !per_test_confirmed {
                    let mut gone = obs.hints.rootdirs.iter().filter(|d| !d.exists());
                    reasons.extend(gone.next().map(|d| format!(
                        "pytest ran in `rootdir: {}`, which is not there any more, so its results are not taken for those of this project. Run it here, or keep that directory out of `test_command`.",
                        d.display()
                    )));
                }
                if !failed.is_empty() {
                    reasons.push(format!(
                        "Mapped test(s) reported failing by the runner: {}",
                        failed.join(", ")
                    ));
                    hard_failed = true;
                } else if !(missing.is_empty() && parts.is_empty()) && obs.complete {
                    if !missing.is_empty() {
                        reasons.push(format!(
                            "Mapped test(s) never observed running (not compiled, not collected, or ignored): {}{}",
                            missing.join(", "),
                            go_left_out(&active_tests, &missing)
                        ));
                    }
                    if !parts.is_empty() {
                        reasons.push(format!(
                            "Mapped subtest(s) skipped or not run, by the runner's results: {}",
                            parts.join(", ")
                        ));
                    }
                    force_not_tested = true;
                } else if !(missing.is_empty() && parts.is_empty()) {
                    missing.extend(parts);
                    let way_out = match beside.cut {
                        true => {
                            ". The output is too long to be kept, and a part in its middle is left out: print less, or give a results file of the runner in `[project] results` (JUnit XML, TRX)"
                        }
                        false => "",
                    };
                    reasons.push(format!(
                        "The runner's output or its results files are incomplete; could not confirm that these mapped test(s) ran: {}{way_out}",
                        missing.join(", ")
                    ));
                    force_inconclusive = true;
                } else if !unclear.is_empty() {
                    reasons.push(format!(
                        "Other tests have the same name, and the runner's results do not tell which of them ran: {}. Give each its own name, or use results that name the file or class{}.{}",
                        unclear.join(", "),
                        if obs.located.is_empty() {
                            " (JUnit XML, `[project] results`)"
                        } else {
                            ""
                        },
                        // Cargo names the crate, and runs all of a workspace.
                        if active_tests.iter().any(|t| !t.file.ends_with(".rs")) {
                            " Packages with the same paths are told apart when the command itself starts the runner in one of them (`cd svc && pytest`), not a script or `make`"
                        } else {
                            ""
                        }
                    ));
                    force_inconclusive = true;
                } else if !doubtful.is_empty() {
                    reasons.push(format!(
                        "The runner's results do not show that these mapped test(s) ran and checked something: {}",
                        doubtful.join("; ")
                    ));
                    force_inconclusive = true;
                }
            }
            None if active_tests.iter().any(|t| beside.is_failed(t)) => {
                let failed = active_tests.iter().filter(|t| beside.is_failed(t));
                let failed: Vec<&str> = failed.map(|t| t.name.as_str()).collect();
                reasons.push(format!(
                    "Mapped test(s) reported failing by the runner: {}",
                    failed.join(", ")
                ));
                hard_failed = true;
            }
            None => {
                let shown = |t: &TestCase| {
                    let can = &beside.can_skip;
                    beside.outcome.failed.is_none()
                        && crate::observed_match::is_shown(can, &beside.focuses, tests, t, spec)
                };
                unlisted.extend(active_tests.iter().copied().filter(|t| !shown(t)));
                per_test_confirmed = unlisted.is_empty();
            }
        }
        let confirmed = per_test_confirmed && unlisted.is_empty();
        let is_of_others = |t: &TestCase| match observed {
            Some((_, m)) if m.of(t) != Observation::NotObserved => m.may_be_beside(t),
            // Lines of `unittest -v` or `minitest -v` are what credits it.
            _ => beside.runners.may_be_beside(t),
        };
        let listed = |is: &dyn Fn(&TestCase) -> bool| {
            let of = active_tests.iter().filter(|t| confirmed && is(t));
            let of: Vec<String> = of.map(|t| format!("{} ({})", t.name, t.file)).collect();
            of.join(", ")
        };
        let others = listed(&is_of_others);
        let open = listed(&|t| beside.runners.may_be_elsewhere(t));
        if !others.is_empty() {
            limitations.push(format!(
                "Where the test command starts the runner could not be read from it, and a directory beside this project has the same test file(s), so these results may be those of that one: {others}. Start the runner in `test_command` itself (`cd svc && pytest`), or use results that say where they were made (`pytest -v` with its header, or whole paths). For a command that runs `make`, this is said when the name of that directory is in what `make` reads, or something there that makes names (functions, `*`)."
            ));
        } else if !open.is_empty() {
            limitations.push(format!(
                "What the test command gives the runner is put together when it runs, and a directory beside this project has the same test(s), so these results may be those of that one: {open}. Write the directories in `test_command` itself (`pytest tests`)."
            ));
        }
        let copies = active_tests.iter().filter(|_| confirmed);
        let copies: BTreeSet<String> = copies.filter_map(|t| beside.runners.copy_of(t)).collect();
        if !copies.is_empty() {
            let copies: Vec<String> = copies.into_iter().collect();
            limitations.push(format!(
                "The test command runs `{}`, which has test file(s) named like those of this requirement and is not among the files of the project (git ignores it). If they are built from the tests that are mapped, build them in `test_command` each time: these results are those of an old copy otherwise.",
                copies.join("`, `")
            ));
        }
        if let Some(failed) = beside.outcome.failed.as_ref().filter(|_| confirmed) {
            limitations.push(format!(
                "The test command exited 0, but {failed}. The results name each mapped test of this requirement as passed, and that is all that speaks for it."
            ));
        }
        let skips = beside.skips.or(beside.also.as_ref().map(|(s, _)| *s));
        // Any of those that failed can be the one that is mapped.
        if !unlisted.is_empty() && beside.outcome.failed.is_some() && !hard_failed {
            let names: Vec<&str> = unlisted.iter().map(|t| t.name.as_str()).collect();
            let names = names.join(", ");
            let silent = beside.outcome.failed.as_ref();
            reasons.push(match silent.filter(|_| beside.outcome.is_silent()) {
                Some(why) => format!(
                    "The command exited 0, but {why}: nothing shows that these mapped test(s) passed: {names}"
                ),
                None => format!(
                    "The runner reports failures and does not name each test, so these mapped test(s) can be among them: {names}. Use {}",
                    crate::observed_match::names_each(&unlisted, skips, &beside.runners)
                ),
            });
            force_inconclusive = true;
        }
        if !unlisted.is_empty() && !(hard_failed || force_not_tested || force_inconclusive) {
            per_test_confirmed = false;
            let way_out = crate::observed_match::names_each(&unlisted, skips, &beside.runners);
            let nameless = observed.is_some_and(|(_, m)| unlisted.iter().any(|t| m.is_nameless(t)));
            if nameless || beside.skips.is_some() && beside.runners.is_outside() {
                let names: Vec<&str> = unlisted.iter().map(|t| t.name.as_str()).collect();
                limitations.push(format!(
                    "The test command starts the runner outside of this project or gives it files that are none of its own, and what it prints does not say whose each test is, so it is no evidence for these mapped test(s): {}. Start the runner in the directory of this project, give it only the tests of the project, and use {way_out}.",
                    names.join(", ")
                ));
            } else {
                limitations.push(format!(
                    "Per-test execution could not be observed from the runner's output format; the suite's exit code is the only runtime evidence. Use {way_out} for per-test evidence."
                ));
            }
            limitations.extend(crate::observed_match::not_named(
                &unlisted,
                skips,
                &beside.runners,
            ));
            let (mut missing, mut counted, mut perhaps) = (Vec::new(), Vec::new(), Vec::new());
            let (mut unchecked, mut shared, mut count) = (Vec::new(), Vec::new(), 0);
            let (mut filtered, mut out_by_filter) = (Vec::new(), 0);
            let mut not_in_list = Vec::new();
            for t in &unlisted {
                if let Some(why) =
                    crate::observed_match::unchecked_subtests(&beside.focuses, tests, t, spec)
                        .filter(|_| !is_beside(t))
                {
                    unchecked.push(format!("{} ({}:{}): {why}", t.name, t.file, t.line));
                }
                let said = beside.skips.and_then(|skips| {
                    crate::observed_match::skipped_of(
                        skips,
                        &beside.can_skip,
                        tests,
                        &beside.focuses,
                        t,
                        spec,
                    )
                });
                let said = said.or_else(|| beside.skipped_beside(tests, t, spec));
                let left_out = beside.can_skip.left_out(&beside.filtered, t);
                if left_out > 0 {
                    filtered.push(t.name.clone());
                    out_by_filter = out_by_filter.max(left_out);
                }
                match said {
                    Some(Skipped::Named(why)) => missing.push(format!("{} ({why})", t.name)),
                    Some(Skipped::Shared) => {
                        shared.push(format!("{} ({}:{})", t.name, t.file, t.line));
                    }
                    Some(Skipped::Counted(n)) => {
                        count = count.max(n);
                        counted.push(t.name.clone());
                    }
                    Some(Skipped::Perhaps(n)) => {
                        count = count.max(n);
                        perhaps.push(t.name.clone());
                    }
                    Some(Skipped::Unread) => unchecked.push(format!(
                        "{} ({}:{}: a test was skipped whose title nothing in the source has, and this one has a title that cannot be read there. Write the title out in the call)",
                        t.name, t.file, t.line
                    )),
                    Some(Skipped::Unlisted) => not_in_list.push(t.name.clone()),
                    None => {}
                }
            }
            if !missing.is_empty() {
                reasons.push(format!(
                        "Mapped test(s) never observed running (not compiled, not collected, or ignored): {}",
                        missing.join(", ")
                    ));
                force_not_tested = true;
            } else if !shared.is_empty() {
                reasons.push(format!(
                        "A test of this name was skipped, and the runner's results do not tell which of those with it ran: {}. Give each its own name, or use results that name the file",
                        shared.join(", ")
                    ));
                force_inconclusive = true;
            } else if !counted.is_empty() {
                reasons.push(format!(
                        "The run skipped {count} test(s) without naming them, which is every test that can be skipped, these mapped test(s) among them: {}. To see which ran, use {way_out}",
                        counted.join(", ")
                    ));
                force_inconclusive = true;
            } else if !unchecked.is_empty() {
                reasons.push(format!(
                        "The runner's results do not show that these mapped test(s) ran and checked something: {}",
                        unchecked.join("; ")
                    ));
                force_inconclusive = true;
            } else if !perhaps.is_empty() {
                limitations.push(format!(
                        "The run skipped {count} test(s), and its output does not tell whether these mapped test(s) ran: {}. To see that, use {way_out}.",
                        perhaps.join(", ")
                    ));
            }
            if !not_in_list.is_empty() && !(force_not_tested || force_inconclusive) {
                limitations.push(format!(
                    "Node's list does not show these mapped test(s) for sure: {}. Another test or a suite has the title too, it cannot be read in the source, the list is not whole, or it is not that of every `node --test` in the command. If their file ended its process itself (`process.exit(0)`), they did not run, and that is not seen. To see it, write the titles out, give each its own, and use `--test-reporter=tap` for every run.",
                    not_in_list.join(", ")
                ));
            }
            if !filtered.is_empty() && !(force_not_tested || force_inconclusive) {
                limitations.push(format!(
                        "The runner says that {out_by_filter} test(s) were left out or skipped, and its output does not tell whether these mapped test(s) ran: {}. To see that, use {way_out}.",
                        filtered.join(", ")
                    ));
            }
        }
        if !(hard_failed || force_not_tested || force_inconclusive) {
            limitations.extend(told_beside_others(&beside_others));
        }
    }

    let mut left_out_in_source = false;
    // One rule for each way to leave a test out: the source says that it is
    // skipped, and no result says that it passed all the same. What is found
    // about that (nothing, for a sibling of `.only`; or it is suppressed, or
    // fits the budget) decides whether the run fails, never what was seen.
    if !(hard_failed || force_not_tested || force_inconclusive) {
        let passed = |t: &TestCase| {
            observed.is_some_and(|(_, m)| m.for_requirement(t, spec).0 == Observation::Passed)
        };
        let idle = matched.iter().filter(|t| t.skipped && !passed(t));
        let idle: Vec<String> = idle
            .map(|t| format!("{} ({}:{})", t.name, t.file, t.line))
            .collect();
        if !idle.is_empty() {
            (per_test_confirmed, left_out_in_source) = (false, true);
            limitations.push(format!(
                "{SKIPPED_IN_SOURCE} (by a skip or `todo` mark on the test, its suite or its set-up, or by `.only` on another test), and that no result shows passing: {}. The other tests do not speak for them, so the evidence level is `traced` at most. Let them run, or take the requirement off them.",
                first_of(&idle)
            ));
        }
    }

    // The same of a tag over a test that is commented out, or that only its
    // form shows to be one: the other tests of the requirement do not speak
    // for that one. A tag that is over neither lowers nothing.
    if !(matched.is_empty() || hard_failed || force_not_tested || force_inconclusive) {
        let names = |id: &str| {
            let mut own = std::iter::once(&spec.id).chain(&spec.tests);
            own.any(|own| own.eq_ignore_ascii_case(id))
        };
        for test in [true, false] {
            let of = beside.loose.iter().filter(|(_, t)| {
                names(&t.id) && test == matches!(t.over, Over::Call(_) | Over::CommentedOut)
            });
            let at: Vec<String> = of.map(|(file, t)| format!("{file}:{}", t.line)).collect();
            if at.is_empty() {
                continue;
            }
            let at = first_of(&at);
            if test {
                (per_test_confirmed, left_out_in_source) = (false, true);
                limitations.push(format!(
                    "{NOT_DECLARED} that is commented out, or that is declared in a way CodeProof does not read, and no result shows it passing: {at}. The other tests do not speak for it, so the evidence level is `traced` at most. Declare it with `test` or `it` itself, a suite with `describe` and the tests written in it, and let it run, or take the tag away."
                ));
            } else {
                limitations.push(format!(
                    "Tag(s) of this requirement bind to no test: {at}. Put each directly above its test, without a blank line between."
                ));
            }
        }
    }

    // What takes the place of a test has its name in the results too, and one
    // that only stores its failure passes. As for one that is skipped, the
    // other tests do not speak for it.
    let rebound = |t: &&TestCase| {
        let at = (t.file.clone(), t.line);
        beside.rebound.contains_key(&at) || beside.split_checks.contains_key(&at)
    };
    let only_debug = |t: &TestCase| beside.only_debug.contains(&(t.file.clone(), t.line));
    // An assertion that the run leaves out lets its test pass.
    let left_out = |t: &TestCase| {
        beside.no_debug_asserts && only_debug(t)
            || beside.unasserted.contains(&(t.file.clone(), t.line))
    };
    let in_doubt = active_tests.iter().any(|t| rebound(t) || left_out(t));
    per_test_confirmed &= !in_doubt;

    for t in &active_tests {
        let note = observed.and_then(|(_, m)| m.note(t, spec));
        if let Some(why) = note.filter(|_| !(force_not_tested || force_inconclusive)) {
            limitations.push(format!("{} ({}:{}): {why}.", t.name, t.file, t.line));
        }
        if let Some(why) = crate::observed_match::unread_subtests(&beside.focuses, tests, t, spec) {
            limitations.push(format!("{} ({}:{}): {why}.", t.name, t.file, t.line));
        }
        if beside.unwaited.contains(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}) checks only inside a task that nothing visibly waits for; if it does not end in time, its failure is not seen.",
                t.name, t.file, t.line
            ));
        }
        if beside.unread_handlers.contains(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}) checks only inside a promise that hands a failure to a function that was not read; if that does not throw, the test passes whatever the code does. Leave the handler out, or write it in the test.",
                t.name, t.file, t.line
            ));
        }
        if beside.by_keyword.contains(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}) checks only by Java's `assert`, which does nothing where assertions are switched off. Use an assertion of the test library: `assertEquals(4, price(2))`.",
                t.name, t.file, t.line
            ));
        }
        let by = beside.rebound.get(&(t.file.clone(), t.line));
        if by == Some(&0) {
            let mut given = beside.given.get(&t.file).into_iter().flatten();
            let to = given.find(|(at, _)| (t.line..=t.end_line).contains(at));
            let to = to.map_or(
                "a hook that runs after the test, a fixture, or the test that a helper gives it back to,".into(),
                |(_, to)| {
                    format!(
                        "`{}`, which is not seen to fail by it,",
                        crate::analyzer::clip_chars(to, 60)
                    )
                },
            );
            limitations.push(format!(
                "{} ({}:{}) only stores that it failed. What {to} does with that is not judged, so a result of the test earns no more than the evidence level `traced`. Raise the error again where it is caught, or assert in the test on what it stores.",
                t.name, t.file, t.line
            ));
        } else if let Some(by) = by {
            limitations.push(format!(
                "{} ({}:{}) may not be the test that runs: line {by} may give its name another meaning, so a result under that name earns no more than the evidence level `traced`. Define it once, and bind its name nowhere else.",
                t.name, t.file, t.line
            ));
        }
        if let Some(two) = beside.split_checks.get(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}) checks only by {two}, so a result of the test earns no more than the evidence level `traced`. Make sure that it checks something, or assert in the test as well.",
                t.name, t.file, t.line
            ));
        }
        if left_out(t) && !only_debug(t) {
            limitations.push(format!(
                "{} ({}:{}): pytest says that assertions are not executed and failing tests pass, so a result of it earns no more than the evidence level `traced`. Run it without `python -O` and `PYTHONOPTIMIZE`, or without `--assert=plain`.",
                t.name, t.file, t.line
            ));
        }
        if only_debug(t) {
            let mut so = "which does nothing in a build without debug assertions (`--release`, `debug-assertions = false`)";
            if beside.no_debug_asserts {
                so = "which this run seems to be built without, so a result of it earns no more than the evidence level `traced`";
            }
            limitations.push(format!(
                "{} ({}:{}) checks only by `debug_assert`, {so}. Use `assert!` or `assert_eq!` in tests.",
                t.name, t.file, t.line
            ));
        }
        if beside.unread_checks.contains(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}) checks only by a call that may check nothing: what is named as an assertion was not found or not followed, is a `debug_assert!`, which a release build leaves out, or not every arm of a macro checks something. Assert in the test as well: `assert_eq!(price(2), 4)`.",
                t.name, t.file, t.line
            ));
        }
        if beside.unsure_output.contains(&(t.file.clone(), t.line)) {
            limitations.push(format!(
                "{} ({}:{}): it is not known whether what it prints comes from the project's code. Print what a call gives back: `fmt.Println(Refund(5, 3))`.",
                t.name, t.file, t.line
            ));
        }
    }

    // Where each test has a result of its own, that says it.
    let go = active_tests.iter().filter(|t| t.file.ends_with(".go"));
    let mut dirs: BTreeSet<&Path> = go.filter_map(|t| Path::new(&t.file).parent()).collect();
    dirs.retain(|_| !per_test_confirmed);
    for (file, line) in dirs.iter().filter_map(|d| beside.unsure_mains.get(*d)) {
        limitations.push(format!(
            "`TestMain` ({file}:{line}) may end with 0 although a test failed: CodeProof cannot tell whether what it does with the result of `m.Run` always ends otherwise. End it with `os.Exit(m.Run())`, or run `go test -v`, whose output names each test."
        ));
    }

    // The other entries go on to match, and hide that a test is gone. Without
    // any, there is a reason above.
    if !matched.is_empty() {
        let [gone, doubtful] = crate::dead_names::told(&beside.dead_names, spec);
        if let Some(gone) = gone {
            reasons.push(gone);
            force_inconclusive = true;
        }
        limitations.extend(doubtful);
    }

    let unclear: Vec<_> = active_tests.iter().filter(|t| t.only_stand_ins).collect();
    if !unclear.is_empty() {
        let mut names: Vec<_> = unclear.iter().take(3).map(|t| t.name.as_str()).collect();
        let more = format!("{} more", unclear.len() - names.len());
        names.extend((unclear.len() > 3).then_some(more.as_str()));
        limitations.push(format!(
            "{}{} asserts only what its own stand-in gives back; whether the project's code worked on that cannot be told",
            if unclear.len() > 1 { "Each of " } else { "" },
            names.join(", "),
        ));
    }

    // Check configured behavioral contracts linked to this requirement
    if req_contracts
        .iter()
        .any(|c| matches!(c.outcome, ContractOutcome::Failed | ContractOutcome::Error))
    {
        reasons.push("One or more behavioral contract checks failed or errored".to_string());
        hard_failed = true;
    } else if spec.evidence.require_contracts {
        if req_contracts.is_empty() {
            reasons
                .push("Requirement policy requires contracts, but none are configured".to_string());
            force_inconclusive = true;
        } else if req_contracts
            .iter()
            .any(|c| c.outcome == ContractOutcome::Skipped)
        {
            reasons.push(
                "Required behavioral contracts were skipped (pass --run-contracts)".to_string(),
            );
            force_inconclusive = true;
        }
    }

    // Check requirement-specific runtime & mutation evidence policies (`[requirements.evidence]`)
    if spec.evidence.runtime_required
        || spec.evidence.min_line_coverage.is_some()
        || spec.evidence.min_branch_coverage.is_some()
    {
        match &coverage_evidence {
            None => {
                reasons.push(
                    "Requirement evidence policy requires runtime coverage (--coverage)"
                        .to_string(),
                );
                force_inconclusive = true;
            }
            Some(cov) => {
                if spec.evidence.runtime_required && !cov.unexecuted_files.is_empty() {
                    reasons.push(format!(
                        "Mapped production file(s) had 0 executed lines at runtime: {}",
                        cov.unexecuted_files.join(", ")
                    ));
                    hard_failed = true;
                }
                if let Some(min_line) = spec.evidence.min_line_coverage {
                    match cov.line_coverage_pct {
                        Some(pct) if pct < min_line => {
                            reasons.push(format!(
                                "Line coverage {pct:.1}% is below required {min_line:.1}%"
                            ));
                            hard_failed = true;
                        }
                        None => {
                            reasons.push("No instrumented lines in runtime coverage".to_string());
                            force_inconclusive = true;
                        }
                        Some(_) => {}
                    }
                }
                if let Some(min_br) = spec.evidence.min_branch_coverage {
                    match cov.branch_coverage_pct {
                        Some(pct) if pct < min_br => {
                            reasons.push(format!(
                                "Branch coverage {pct:.1}% is below required {min_br:.1}%"
                            ));
                            hard_failed = true;
                        }
                        None => {
                            reasons
                                .push("No instrumented branches in runtime coverage".to_string());
                            force_inconclusive = true;
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }

    if spec.evidence.min_evaluated_mutants.is_some()
        || spec.evidence.min_conclusive_rate.is_some()
        || spec.evidence.min_mutation_score.is_some()
    {
        match &mutation_evidence {
            None => {
                reasons.push(
                    "Requirement evidence policy requires mutation testing (--mutate)".to_string(),
                );
                force_inconclusive = true;
            }
            Some(me) => {
                if let Some(min_eval) = spec.evidence.min_evaluated_mutants
                    && (killed_mutants + surviving_mutants) < min_eval
                {
                    reasons.push(format!(
                        "Only {} conclusive mutant(s) evaluated (required >= {min_eval})",
                        killed_mutants + surviving_mutants
                    ));
                    force_inconclusive = true;
                }
                if let Some(min_rate) = spec.evidence.min_conclusive_rate {
                    match me.conclusive_rate_pct {
                        Some(rate) if rate < min_rate => {
                            reasons.push(format!(
                                "Mutation conclusive rate {rate:.1}% is below required {min_rate:.1}%"
                            ));
                            force_inconclusive = true;
                        }
                        None => {
                            reasons.push("No mutants tested for requirement".to_string());
                            force_inconclusive = true;
                        }
                        Some(_) => {}
                    }
                }
                if let Some(min_score) = spec.evidence.min_mutation_score {
                    match me.conclusive_score_pct {
                        Some(score) if score < min_score => {
                            reasons.push(format!(
                                "Requirement mutation score {score:.1}% is below required {min_score:.1}%"
                            ));
                            hard_failed = true;
                        }
                        Some(score)
                            if leans_on_unexplained(
                                me.killed,
                                me.survived,
                                me.infra_errors,
                                min_score,
                            ) =>
                        {
                            reasons.push(unexplained(score, me.infra_errors, min_score));
                            force_inconclusive = true;
                        }
                        None => {
                            reasons.push(
                                "Zero conclusive mutants completed for requirement".to_string(),
                            );
                            force_inconclusive = true;
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }

    if !hard_failed && !force_not_tested && !force_inconclusive {
        if surviving_mutants > 0 || !related_findings.is_empty() {
            if surviving_mutants > 0 {
                reasons.push(format!(
                    "{surviving_mutants} surviving mutant(s) in mapped files"
                ));
            }
            if !related_findings.is_empty() {
                reasons.push(format!(
                    "{} integrity/behavioral finding(s) in mapped code/tests",
                    related_findings.len()
                ));
            }
            force_weak = true;
        } else if mutation.is_some() && conclusive_mutants == 0 && inconclusive_mutants > 0 {
            reasons.push(format!(
                "All {inconclusive_mutants} mapped mutant(s) were inconclusive (timeout/compile/infra)"
            ));
            force_inconclusive = true;
        }
    }

    // Evidence ladder: how much the passing result actually shows.
    let mut evidence_level = if hard_failed || force_not_tested || force_inconclusive {
        EvidenceLevel::None
    } else if per_test_confirmed {
        let mutants_killed_all = mutation_evidence
            .as_ref()
            .is_some_and(|m| m.killed > 0 && m.survived == 0);
        let contracts_passed = !req_contracts.is_empty()
            && req_contracts
                .iter()
                .all(|c| c.outcome == ContractOutcome::Passed);
        if mutants_killed_all || contracts_passed {
            EvidenceLevel::Confirmed
        } else {
            EvidenceLevel::Tested
        }
    } else if runtime_status == RuntimeEvidenceStatus::Passed {
        EvidenceLevel::Traced
    } else {
        EvidenceLevel::None
    };
    let required_level = spec.evidence.min_level.or(global_min_level);
    if let Some(required) = required_level
        && !hard_failed
        && !force_not_tested
        && !force_inconclusive
        && evidence_level < required
    {
        reasons.push(format!(
            "Evidence level `{}` is below the required `{}`{}",
            evidence_level.label(),
            required.label(),
            match required {
                _ if left_out_in_source => {
                    " (a test of it is skipped, commented out, or declared in a way CodeProof does not read, see the limitations: let it run, declare it with `test` or `it` itself, or take the requirement off it)"
                }
                _ if in_doubt => " (a result of its test may not say that it holds, see the limitations)",
                EvidenceLevel::Confirmed => " (run with --mutate or add behavioural contracts)",
                EvidenceLevel::Tested => " (use a runner output that names each test)",
                _ => "",
            }
        ));
        force_inconclusive = true;
        evidence_level = EvidenceLevel::None;
    }

    let status = if hard_failed {
        EvidenceStatus::Failed
    } else if force_not_tested {
        EvidenceStatus::NotTested
    } else if force_inconclusive {
        EvidenceStatus::Inconclusive
    } else if force_weak {
        EvidenceStatus::Weak
    } else {
        EvidenceStatus::Verified
    };

    if inconclusive_mutants > 0 {
        limitations.push(format!(
            "{inconclusive_mutants} mapped mutant(s) had inconclusive execution (timeout, compile error, or infra error)."
        ));
    }

    RequirementResult {
        id: spec.id.clone(),
        title: spec.title.clone(),
        criticality: spec.criticality,
        status,
        evidence_level,
        runtime_evidence: runtime_status,
        matched_tests: matched_names,
        total_assertions,
        surviving_mutants,
        related_findings: related_findings.len(),
        reasons,
        limitations,
        mutation_evidence,
        coverage_evidence,
        contract_results: req_contracts,
    }
}

fn evaluate_thresholds(
    config: &CodeProofConfig,
    findings: &[Finding],
    requirements: &[RequirementResult],
    runtime_status: RuntimeEvidenceStatus,
    test_run: Option<&TestRunSummary>,
    mutation: Option<&MutationSummary>,
    contract_results: &[ContractResult],
) -> (Vec<String>, Vec<String>) {
    let mut hard_failures = Vec::new();
    let mut inconclusive = Vec::new();

    match runtime_status {
        RuntimeEvidenceStatus::Failed => {
            if let Some(tr) = test_run {
                hard_failures.push(format!(
                    "Baseline test command `{}` failed with exit code {}",
                    tr.command, tr.exit_code
                ));
            }
        }
        RuntimeEvidenceStatus::TimedOut => {
            inconclusive.push("Baseline test command timed out".to_string());
        }
        RuntimeEvidenceStatus::ZeroTests => {
            let mut gate = "Baseline test command exited 0 but executed 0 tests".to_string();
            if let Some(tr) = test_run {
                if tr.failures.seen.only_plans {
                    gate.push_str(": every part of it only lists or plans them, or prints its help, as it is given or as its configuration has it (`--co`, `--setup-only`, `--dry-run`, `--help`). Let it run the tests");
                }
                if !tr.refused_results.is_empty() {
                    let why = tr.refused_results.join("; ");
                    gate.push_str(&format!(". Results that were not read: {why}"));
                }
            }
            inconclusive.push(gate);
        }
        RuntimeEvidenceStatus::NotExecuted => {
            if !config.requirements.is_empty() {
                inconclusive.push(
                    "Runtime tests were not executed (--skip-tests or missing test_command)"
                        .to_string(),
                );
            }
        }
        RuntimeEvidenceStatus::Passed => {
            // Results files were configured as the per-test evidence, and
            // none could be used: the run's own results are missing.
            if let Some(tr) = test_run
                && !config.project.results.is_empty()
                && !tr.observed_tests.as_ref().is_some_and(|o| {
                    o.formats
                        .iter()
                        .any(|f| crate::results_import::is_file_format(f))
                })
            {
                let why = if tr.refused_results.is_empty() {
                    "no file matched".to_string()
                } else {
                    tr.refused_results.join("; ")
                };
                inconclusive.push(format!(
                    "Configured results files ({}) yielded no results for this run: {why}",
                    config.project.results.join(", ")
                ));
            }
        }
    }

    let placeholders = findings
        .iter()
        .filter(|f| {
            f.kind == FindingKind::PlaceholderImpl || f.kind == FindingKind::MockedProduction
        })
        .count();
    if placeholders > config.thresholds.max_placeholders {
        hard_failures.push(format!(
            "Found {placeholders} placeholder/mocked implementation(s) (max allowed: {})",
            config.thresholds.max_placeholders
        ));
    }

    let secrets = findings
        .iter()
        .filter(|f| f.kind == FindingKind::HardcodedSecret)
        .count();
    if secrets > config.thresholds.max_secrets {
        hard_failures.push(format!(
            "Found {secrets} hardcoded secret(s) (max allowed: {})",
            config.thresholds.max_secrets
        ));
    }

    let skipped = findings
        .iter()
        // A focused test (`.only`, `fit`) skips every sibling it does not
        // focus: it counts against the same budget.
        .filter(|f| matches!(f.kind, FindingKind::SkippedTest | FindingKind::FocusedTest))
        .count();
    if skipped > config.thresholds.max_skipped_tests {
        hard_failures.push(format!(
            "Found {skipped} skipped or focused test(s) (max allowed: {})",
            config.thresholds.max_skipped_tests
        ));
    }

    let weak_tests = findings
        .iter()
        .filter(|f| {
            matches!(
                f.kind,
                FindingKind::AssertionlessTest
                    | FindingKind::TautologicalAssertion
                    | FindingKind::DisconnectedAssertion
                    | FindingKind::IgnoredProductionReturn
                    | FindingKind::CriticalBehaviorHiddenBehindMocks
                    | FindingKind::UnawaitedAssertion
            )
        })
        .count();
    if weak_tests > config.thresholds.max_weak_tests {
        hard_failures.push(format!(
            "Found {weak_tests} weak/disconnected test finding(s) (max allowed: {})",
            config.thresholds.max_weak_tests
        ));
    }

    for cr in contract_results {
        if matches!(cr.outcome, ContractOutcome::Failed | ContractOutcome::Error) {
            hard_failures.push(format!(
                "Behavioral contract `{}` ({}) {}: {}",
                cr.name,
                cr.requirement_id,
                cr.outcome.label(),
                cr.message
            ));
        }
    }

    if let Some(min_score) = config.thresholds.min_mutation_score {
        match mutation {
            None => inconclusive.push(format!(
                "Configured min_mutation_score ({min_score:.1}%) could not be verified because mutation testing was not executed"
            )),
            Some(m) => match m.conclusive_score_pct {
                None => inconclusive.push(format!(
                    "Configured min_mutation_score ({min_score:.1}%) could not be verified because 0 conclusive mutants completed"
                )),
                Some(score) if score < min_score => hard_failures.push(format!(
                    "Conclusive mutation score {score:.1}% is below minimum threshold {min_score:.1}%"
                )),
                Some(score) if leans_on_unexplained(m.killed, m.survived, m.infra_errors, min_score) => {
                    inconclusive.push(unexplained(score, m.infra_errors, min_score));
                }
                Some(_) => {}
            },
        }
    }

    if config.thresholds.require_all_requirements {
        for req in requirements {
            match req.status {
                EvidenceStatus::Failed | EvidenceStatus::Weak => {
                    hard_failures.push(format!(
                        "Requirement {} ({}) is {}",
                        req.id,
                        req.title,
                        req.status.label()
                    ));
                }
                EvidenceStatus::NotTested | EvidenceStatus::Inconclusive => {
                    inconclusive.push(format!(
                        "Requirement {} ({}) is {}",
                        req.id,
                        req.title,
                        req.status.label()
                    ));
                }
                EvidenceStatus::Verified | EvidenceStatus::NotApplicable => {}
            }
        }
    }

    (hard_failures, inconclusive)
}

fn compute_trust_score(
    findings: &[Finding],
    requirements: &[RequirementResult],
    runtime_status: RuntimeEvidenceStatus,
    mutation: Option<&MutationSummary>,
) -> u8 {
    let mut score: f64 = 100.0;

    match runtime_status {
        RuntimeEvidenceStatus::Failed => score -= 40.0,
        RuntimeEvidenceStatus::TimedOut | RuntimeEvidenceStatus::ZeroTests => score -= 30.0,
        RuntimeEvidenceStatus::NotExecuted => score -= 25.0,
        RuntimeEvidenceStatus::Passed => {}
    }

    for f in findings {
        let penalty = match f.kind {
            FindingKind::HardcodedSecret => 25.0,
            FindingKind::PlaceholderImpl => 18.0,
            FindingKind::MockedProduction => 15.0,
            FindingKind::RequirementCodeNeverExecuted => 14.0,
            FindingKind::CriticalBehaviorHiddenBehindMocks => 14.0,
            FindingKind::StaleRequirementEvidence => 14.0,
            FindingKind::SkippedTest => 12.0,
            FindingKind::FocusedTest => 12.0,
            FindingKind::TautologicalAssertion => 12.0,
            FindingKind::DisconnectedAssertion => 12.0,
            FindingKind::AssertionlessTest => 10.0,
            FindingKind::IgnoredProductionReturn => 10.0,
            FindingKind::CriticalBranchNotExercised => 8.0,
            FindingKind::SwallowedError => 6.0,
            FindingKind::ExcessiveMocking => 6.0,
            FindingKind::WeakOracle => 6.0,
            FindingKind::UnawaitedAssertion => 6.0,
        };
        score -= penalty;
    }

    if !requirements.is_empty() {
        let non_verified = requirements
            .iter()
            .filter(|r| {
                !matches!(
                    r.status,
                    EvidenceStatus::Verified | EvidenceStatus::NotApplicable
                )
            })
            .count();
        let req_penalty = (non_verified as f64 / requirements.len() as f64) * 35.0;
        score -= req_penalty;
    }

    if let Some(m) = mutation {
        match m.conclusive_score_pct {
            Some(s) => {
                let mut_penalty = ((100.0 - s).max(0.0) / 100.0) * 25.0;
                score -= mut_penalty;
            }
            None if m.tested > 0 => score -= 15.0,
            None => {}
        }
    }

    score.clamp(0.0, 100.0).round() as u8
}

/// Whether `go test` runs it beside the tests, and `-run` or `-skip` can leave
/// it out: a fuzz target or an example.
fn is_go_extra(t: &TestCase) -> bool {
    let is_of = |kind| crate::analyzer::go::is_go_test_name(&t.name, kind);
    t.file.ends_with("_test.go") && (is_of("Fuzz") || is_of("Example"))
}

/// The mapped fuzz targets and examples of Go that are not seen to have run
/// with an input, where another mapped test passed: that one is the evidence,
/// and these are only named (`-run ^Test` is common, and the seeds of a target
/// can come from anywhere). With why, if there is more to say than that.
fn go_beside_others<'t>(
    active: &[&&'t TestCase],
    matches: Option<&crate::observed_match::Matches>,
    unchecked: impl Fn(&TestCase) -> Option<String>,
    spec: &RequirementSpec,
) -> Vec<(&'t TestCase, Option<String>)> {
    if !active.iter().any(|t| is_go_extra(t)) {
        return Vec::new();
    }
    // Without results of each, all that ran passed.
    let unseen = |t: &TestCase| match matches {
        None => unchecked(t).map(Some),
        Some(m) => match m.for_requirement(t, spec) {
            (Observation::NotObserved | Observation::Ignored, why) => Some(why),
            (Observation::Ambiguous, Some(why)) => Some(Some(why)),
            _ => None,
        },
    };
    let passed = |t: &TestCase| match matches {
        None => !is_go_extra(t) && unchecked(t).is_none(),
        Some(m) => m.for_requirement(t, spec).0 == Observation::Passed,
    };
    if !active.iter().any(|t| passed(t)) {
        return Vec::new();
    }
    let extras = active.iter().filter(|t| is_go_extra(t));
    extras.filter_map(|t| Some((**t, unseen(t)?))).collect()
}

/// What the report says of them.
fn told_beside_others(all: &[(&TestCase, Option<String>)]) -> Vec<String> {
    let at = |t: &TestCase| format!("{} ({}:{})", t.name, t.file, t.line);
    let not_run = all.iter().filter(|(_, why)| why.is_none());
    let not_run: Vec<String> = not_run.map(|(t, _)| at(t)).collect();
    let mut out = Vec::new();
    if !not_run.is_empty() {
        out.push(format!(
            "These mapped fuzz target(s) or example(s) are not among the tests that the runner's results have as run, and only the other mapped test(s) are evidence: {}. `-run` and `-skip` of `go test` choose them by name, too: `-run ^Test` leaves them out.",
            not_run.join(", ")
        ));
    }
    let whys = all.iter().filter_map(|(t, why)| Some((t, why.as_ref()?)));
    out.extend(whys.map(|(t, why)| {
        format!(
            "Only the other mapped test(s) are evidence, not {}: {why}.",
            at(t)
        )
    }));
    out
}

/// What to do when a fuzz target or an example is among those that did not
/// run.
fn go_left_out(active: &[&&TestCase], missing: &[String]) -> String {
    let extras = active.iter().filter(|t| is_go_extra(t)).map(|t| &t.name);
    let extra = extras.into_iter().find(|name| missing.contains(name));
    extra.map_or_else(String::new, |name| {
        format!(
            ". `-run` and `-skip` of `go test` choose fuzz targets and examples by name, too: `-run ^Test` leaves {name} out. Run them without, or map a test as well, in a run whose exit code counts"
        )
    })
}

/// Why the report names no commit, and what follows from that.
fn no_commit_note(root: &Path) -> String {
    let why = match crate::git::tracked_files(root) {
        crate::git::Tracked::NoRepository => "the project is in no git repository",
        crate::git::Tracked::Files(_) => "the repository has none",
        crate::git::Tracked::Unknown(_) => {
            "git could not be used here: install it, or name the checkout in git's `safe.directory`"
        }
    };
    format!(
        "No commit was recorded ({why}). A gate compares the files instead: it refuses this report as stale when the sources are others under the same configuration, or tracked files are edited. When another file or the configuration is another, it warns, and a strict gate leaves the report unresolved. Not recorded, and so not compared, are whether a file is executable, and tracked files in `.codeproof/`."
    )
}

fn build_report_limitations(
    manifest: &ArtifactManifest,
    runtime_status: RuntimeEvidenceStatus,
    mutation: Option<&MutationSummary>,
    runtime_cov: Option<&RuntimeEvidenceSummary>,
) -> Vec<String> {
    let digest_note = if manifest.authenticity == AUTHENTICITY_ED25519_SIGNED {
        "Report proof_hash is signed with Ed25519 (`signature` field); verify with `codeproof check-proof --verify-key <PUB.pem>`.".to_string()
    } else {
        format!(
            "Integrity digest (`proof_hash`) uses `{}`; it detects accidental edits but is not a cryptographic signature.",
            manifest.authenticity
        )
    };
    let mut notes = vec![
        digest_note,
        "Heuristic trust_score (0-100) is a weighted summary indicator, not a calibrated probability of software correctness.".to_string(),
        "AST-guided mutation testing cannot automatically distinguish semantically equivalent mutants from real test blind spots.".to_string(),
    ];

    if manifest.environment.execution_mode == ExecutionMode::Isolated {
        notes.push(format!(
            "ExecutionMode::Isolated ran commands inside hardened container image `{}` (runtime `{}`, --network none, --read-only rootfs, --cap-drop ALL, no-new-privileges:true, --pids-limit 256).",
            manifest
                .environment
                .container_image
                .as_deref()
                .unwrap_or("unspecified"),
            manifest
                .environment
                .container_runtime
                .as_deref()
                .unwrap_or("auto"),
        ));
    }
    if manifest.environment.execution_mode == ExecutionMode::Brokered {
        notes.push("ExecutionMode::Brokered ran commands through the Sandbox broker (`broker.exec/v1`): OS sandbox on the shared host kernel, egress only to the broker's named grants, a copy of the tree without `.git` and without `target` directories that git ignores; see the broker's audit log for the session. It is not a boundary for hostile multi-tenant code.".to_string());
    }

    if runtime_status != RuntimeEvidenceStatus::Passed {
        notes.push(format!(
            "Runtime test evidence state: {}.",
            runtime_status.label()
        ));
    }
    if let Some(rt) = runtime_cov {
        notes.extend(rt.limitations.clone());
    }
    if let Some(m) = mutation
        && m.timeouts + m.compile_errors + m.infra_errors > 0
    {
        notes.push(format!(
            "Mutation run had {} inconclusive outcome(s) ({} timeout, {} compile error, {} infra error: such a run did not start, or it failed and named no failed test).",
            m.timeouts + m.compile_errors + m.infra_errors,
            m.timeouts,
            m.compile_errors,
            m.infra_errors
        ));
    }

    notes
}

/// Whether a mutation score only reaches its floor as mutants are left out of
/// it whose runs failed without a word on why. They can be mutants that no test
/// saw, so they must not lift it unseen.
fn leans_on_unexplained(killed: usize, survived: usize, infra: usize, min_score: f64) -> bool {
    let all = killed + survived + infra;
    infra > 0 && (killed as f64) * 100.0 < min_score * all as f64
}

fn unexplained(score: f64, infra: usize, min_score: f64) -> String {
    format!(
        "The mutation score {score:.1}% leaves out {infra} mutant(s), not confirmed as killed: the run failed and named no failed test or error, or did not start. If they lived, it would be below the required {min_score:.1}%. Run the test command with such a mutant by hand; a test has to fail, not something else that ends the run (`os._exit(1)`). If a linter or type checker in the test command refused it, run that apart from the tests"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Used up by a package directory, the budget said that a pattern matches
    // nothing.
    #[test]
    fn what_was_not_looked_for_to_the_end_is_said() {
        let dir = tempfile::tempdir().unwrap();
        for at in ["deps/a.js", "deps/b.js", "deps/c.js", "gen/out.py"] {
            let path = dir.path().join(at);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        std::fs::write(dir.path().join(".gitignore"), "deps/\ngen/\n").unwrap();
        let spec: RequirementSpec =
            toml::from_str("id = \"R-1\"\ntitle = \"x\"\nfiles = [\"**/old.py\"]\n").unwrap();
        for (max, to_the_end) in [(3, false), (100, true)] {
            let dead = dead_patterns(dir.path(), std::slice::from_ref(&spec), &[], max);
            assert_eq!(dead.get("**/old.py"), Some(&to_the_end), "{max}");
        }
    }
}
