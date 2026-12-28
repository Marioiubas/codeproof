pub mod operators;

use crate::analyzer::{ScannedFile, build_exclude_globset};
use crate::cache::{MutantCache, compute_mutant_cache_key, should_cache_status};
use crate::config::CodeProofConfig;
use crate::exec::ExecutionPolicy;
use crate::git_diff::DiffScope;
use crate::model::{
    CoverageAttribution, ExecutionGraph, Mutant, MutantResult, MutantStatus, MutationSummary,
    RuntimeEvidenceSummary,
};
use crate::paths::PathExt as _;
use crate::runner::run_command_with_policy;
use anyhow::{Context, Result};
use ignore::WalkBuilder;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::Duration;
use tempfile::TempDir;

/// Options controlling AST-guided mutation testing.
#[derive(Debug, Clone)]
pub struct MutationOptions<'a> {
    pub filter: Option<&'a str>,
    pub max_mutants: usize,
    pub jobs: usize,
    pub diff_scope: Option<&'a DiffScope>,
    pub cache_path: Option<PathBuf>,
    pub source_tree_hash: Option<&'a str>,
    pub config_digest: &'a str,
    pub dependency_digest: &'a str,
    pub env_fingerprint: &'a str,
    pub policy: ExecutionPolicy,
    pub runtime_coverage: Option<&'a RuntimeEvidenceSummary>,
    pub execution_graph: Option<&'a ExecutionGraph>,
    pub full_suite: bool,
    /// With `diff_scope`: skip changed code that no test `impact` selects
    /// can reach (reported in `out_of_scope`). `false` mutates every
    /// changed line, as before 0.37.
    pub impact_scope: bool,
}

impl Default for MutationOptions<'_> {
    fn default() -> Self {
        Self {
            filter: None,
            max_mutants: 25,
            jobs: 0,
            diff_scope: None,
            cache_path: None,
            source_tree_hash: None,
            config_digest: "",
            dependency_digest: "",
            env_fingerprint: "",
            policy: ExecutionPolicy::trusted_local(),
            runtime_coverage: None,
            execution_graph: None,
            full_suite: false,
            impact_scope: true,
        }
    }
}

/// Resolves `jobs == 0` into a sensible automatic worker count (capped at 4).
pub fn resolve_worker_jobs(requested: usize) -> usize {
    if requested > 0 {
        return requested.min(8);
    }
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(2)
}

/// Runs AST-guided mutation testing across isolated temporary workspace copies (in parallel when `jobs > 1`).
///
/// Honest scoring:
/// - `conclusive_score_pct`: `Some(killed / (killed + survived) * 100.0)` when `killed + survived > 0`, else `None`.
/// - `conclusive_rate_pct`: `Some((killed + survived) / tested * 100.0)` when `tested > 0`, else `None`.
/// - Timeouts, compile errors, and infrastructure errors never count as killed mutants. A run
///   that failed and names no failed test or error is one of the latter (1.0.0-rc.12).
pub fn run_mutation_testing(
    root: &Path,
    config: &CodeProofConfig,
    scanned_files: &[ScannedFile],
    opts: &MutationOptions<'_>,
) -> Result<MutationSummary> {
    opts.policy.ensure_can_execute()?;

    let test_command = config
        .project
        .test_command
        .as_deref()
        .context("No test_command configured or detected; cannot run mutation testing")?;

    let gen_limit = if opts.runtime_coverage.is_some() {
        usize::MAX
    } else {
        opts.max_mutants
    };
    // `--diff`: only the changed functions the impact-selected tests reach.
    let reach = opts.diff_scope.filter(|_| opts.impact_scope).map(|d| {
        crate::index::reach::DiffReach::compute(
            scanned_files,
            d,
            crate::analyzer::effective_jobs(opts.jobs),
        )
    });
    let skipped = std::sync::Mutex::new(Vec::new());
    let keep = |m: &Mutant| match reach.as_ref().and_then(|r| r.out_of_scope(m)) {
        None => true,
        Some(o) => {
            let mut list = skipped.lock().unwrap_or_else(|e| e.into_inner());
            list.push(crate::model::SkippedMutant {
                id: m.id.clone(),
                file: m.file.clone(),
                line: m.line,
                operator: m.operator.clone(),
                function: o.function,
                reason: o.reason,
            });
            false
        }
    };
    let generated = operators::generate_mutants_scoped(
        scanned_files,
        opts.filter,
        gen_limit,
        opts.diff_scope,
        &keep,
    );
    let impact_scoped = reach.is_some();
    let out_of_scope = skipped.into_inner().unwrap_or_else(|e| e.into_inner());
    let eligible_candidates = generated.eligible_candidates;
    let mut mutants = generated.selected;
    let mut coverage_guided = false;
    let mut prioritized_covered_candidates = 0usize;

    if let Some(rt) = opts.runtime_coverage {
        coverage_guided = true;
        let cov_map: BTreeMap<&str, BTreeSet<usize>> = rt
            .files
            .iter()
            .map(|f| (f.file.as_str(), f.executed_lines.iter().copied().collect()))
            .collect();
        let (mut covered, uncovered): (Vec<Mutant>, Vec<Mutant>) =
            mutants.into_iter().partition(|m| {
                cov_map
                    .get(m.file.as_str())
                    .is_some_and(|lines| lines.contains(&m.line))
            });
        let covered_selected = covered.len().min(opts.max_mutants);
        prioritized_covered_candidates = covered_selected;
        covered.extend(uncovered);
        covered.truncate(opts.max_mutants);
        mutants = covered;
    }

    let selected_candidates = mutants.len();

    if mutants.is_empty() {
        return Ok(MutationSummary {
            eligible_candidates,
            selected_candidates: 0,
            tested: 0,
            cached_hits: 0,
            killed: 0,
            survived: 0,
            timeouts: 0,
            compile_errors: 0,
            infra_errors: 0,
            conclusive_score_pct: None,
            conclusive_rate_pct: None,
            coverage_guided,
            prioritized_covered_candidates: 0,
            fast_fail_kills: 0,
            results: Vec::new(),
            impact_scoped,
            out_of_scope,
        });
    }

    let mut cache = opts
        .cache_path
        .as_deref()
        .map(MutantCache::load)
        .unwrap_or_default();

    let mut cached_results = Vec::new();
    let mut uncached_mutants = Vec::new();

    // The tree hash covers scanned source files only, but whether a mutant is
    // killed also depends on test drivers, fixtures and golden data. Bind the
    // cache key to every file the sandbox will see.
    // Nothing is cached when git cannot say which files are part of the tree.
    let listed = !matches!(
        crate::git::tracked_files(root),
        crate::git::Tracked::Unknown(_)
    );
    let full_tree_hash = match (&opts.cache_path, opts.source_tree_hash) {
        (Some(_), Some(tree_hash)) if listed => Some(format!(
            "{tree_hash}:{}",
            crate::artifact::input_tree_digest(root)?
        )),
        _ => None,
    };
    let full_tree_hash = full_tree_hash.as_deref();

    if let (Some(_), Some(tree_hash)) = (&opts.cache_path, full_tree_hash) {
        for m in mutants {
            let key = compute_mutant_cache_key(
                &m,
                tree_hash,
                opts.config_digest,
                opts.dependency_digest,
                opts.env_fingerprint,
                test_command,
            );
            if let Some(entry) = cache.get(&key)
                && should_cache_status(entry.status)
            {
                cached_results.push(MutantResult {
                    mutant: m,
                    status: entry.status,
                    duration_ms: entry.duration_ms,
                });
            } else {
                uncached_mutants.push(m);
            }
        }
    } else {
        uncached_mutants = mutants;
    }

    let cached_hits = cached_results.len();
    let mut results = cached_results;

    let per_file_tests =
        build_per_file_test_map(opts.execution_graph, opts.full_suite, test_command);
    let mut fast_fail_kills = 0usize;

    if !uncached_mutants.is_empty() {
        let (fresh_results, ff_kills) = execute_uncached_mutants(
            root,
            config,
            test_command,
            opts.jobs,
            &opts.policy,
            &per_file_tests,
            uncached_mutants,
        )?;
        fast_fail_kills = ff_kills;
        if let (Some(cache_file), Some(tree_hash)) = (&opts.cache_path, full_tree_hash) {
            for r in &fresh_results {
                if should_cache_status(r.status) {
                    let key = compute_mutant_cache_key(
                        &r.mutant,
                        tree_hash,
                        opts.config_digest,
                        opts.dependency_digest,
                        opts.env_fingerprint,
                        test_command,
                    );
                    cache.insert(key, r.status, r.duration_ms);
                }
            }
            let _ = cache.save(cache_file);
        }
        results.extend(fresh_results);
    }

    results.sort_by(|a, b| {
        a.mutant
            .file
            .cmp(&b.mutant.file)
            .then_with(|| a.mutant.line.cmp(&b.mutant.line))
            .then_with(|| a.mutant.column.cmp(&b.mutant.column))
            .then_with(|| a.mutant.operator.cmp(&b.mutant.operator))
    });

    let mut summary = summarize_results(
        eligible_candidates,
        selected_candidates,
        cached_hits,
        results,
    );
    summary.coverage_guided = coverage_guided;
    summary.prioritized_covered_candidates = prioritized_covered_candidates;
    summary.fast_fail_kills = fast_fail_kills;
    summary.impact_scoped = impact_scoped;
    summary.out_of_scope = out_of_scope;
    Ok(summary)
}

/// Computes `MutationSummary` from raw `MutantResult`s with honest conclusive vs inconclusive metrics.
pub fn summarize_results(
    eligible_candidates: usize,
    selected_candidates: usize,
    cached_hits: usize,
    results: Vec<MutantResult>,
) -> MutationSummary {
    let mut killed = 0usize;
    let mut survived = 0usize;
    let mut timeouts = 0usize;
    let mut compile_errors = 0usize;
    let mut infra_errors = 0usize;

    for r in &results {
        match r.status {
            MutantStatus::Killed => killed += 1,
            MutantStatus::Survived => survived += 1,
            MutantStatus::Timeout => timeouts += 1,
            MutantStatus::CompileError => compile_errors += 1,
            MutantStatus::InfraError => infra_errors += 1,
        }
    }

    let tested = results.len();
    let conclusive_total = killed + survived;
    let conclusive_score_pct = if conclusive_total == 0 {
        None
    } else {
        Some(((killed as f64 / conclusive_total as f64) * 1000.0).round() / 10.0)
    };
    let conclusive_rate_pct = if tested == 0 {
        None
    } else {
        Some(((conclusive_total as f64 / tested as f64) * 1000.0).round() / 10.0)
    };

    MutationSummary {
        eligible_candidates,
        selected_candidates,
        tested,
        cached_hits,
        killed,
        survived,
        timeouts,
        compile_errors,
        infra_errors,
        conclusive_score_pct,
        conclusive_rate_pct,
        coverage_guided: false,
        prioritized_covered_candidates: 0,
        fast_fail_kills: 0,
        results,
        impact_scoped: false,
        out_of_scope: Vec::new(),
    }
}

fn build_per_file_test_map(
    graph: Option<&ExecutionGraph>,
    full_suite: bool,
    test_command: &str,
) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(eg) = graph else {
        return map;
    };
    if full_suite
        || eg.attribution != CoverageAttribution::PerTest
        || test_command.trim() != "cargo test"
    {
        return map;
    }
    for edge in &eg.edges {
        if edge.attribution == CoverageAttribution::PerTest
            && !edge.test_name.is_empty()
            && edge
                .test_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
        {
            let entry = map.entry(edge.target_file.clone()).or_default();
            if !entry.contains(&edge.test_name) {
                entry.push(edge.test_name.clone());
            }
        }
    }
    map
}

fn execute_uncached_mutants(
    root: &Path,
    config: &CodeProofConfig,
    test_command: &str,
    requested_jobs: usize,
    policy: &ExecutionPolicy,
    per_file_tests: &BTreeMap<String, Vec<String>>,
    mutants: Vec<Mutant>,
) -> Result<(Vec<MutantResult>, usize)> {
    let workspace = TempDir::new().context("Failed to create temporary mutation workspace")?;
    // Removed if CodeProof is interrupted (SIGINT, SIGTERM) mid-run; the
    // workers' test commands are killed by the runner's own registration.
    let _cleanup = crate::interrupt::register(crate::interrupt::Cleanup::Tree(
        workspace.path().to_path_buf(),
    ));
    let worker_count = resolve_worker_jobs(requested_jobs)
        .min(mutants.len())
        .max(1);

    let mut buckets: Vec<Vec<Mutant>> = vec![Vec::new(); worker_count];
    for (idx, mutant) in mutants.into_iter().enumerate() {
        buckets[idx % worker_count].push(mutant);
    }

    let mut worker_sandboxes: Vec<(PathBuf, Option<PathBuf>, Tree)> =
        Vec::with_capacity(worker_count);
    // Never written to: what a test run changed is copied back from here.
    let pristine = workspace.path().join("pristine");
    fs::create_dir_all(&pristine)?;
    let names = copy_project_to_workspace(root, &pristine, config)?;

    for worker_idx in 0..worker_count {
        let sb = workspace.path().join(format!("repo-{worker_idx}"));
        fs::create_dir_all(&sb)?;
        copy_entries(&pristine, &sb, &names)?;
        let tree = Tree::of(&sb, &pristine, names.clone());
        let tgt = if sb.join("Cargo.toml").exists() {
            let t = workspace.path().join(format!("cargo-target-{worker_idx}"));
            fs::create_dir_all(&t)?;
            Some(t)
        } else {
            None
        };
        worker_sandboxes.push((sb, tgt, tree));
    }

    let turns = Turns::new(worker_count);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for (bucket, (sb_dir, tgt_dir, mut tree)) in buckets.into_iter().zip(worker_sandboxes) {
            let turns = &turns;
            handles.push(scope.spawn(move || -> Result<(Vec<MutantResult>, usize)> {
                run_worker_bucket(
                    bucket,
                    &sb_dir,
                    tgt_dir.as_deref(),
                    &mut tree,
                    test_command,
                    policy,
                    per_file_tests,
                    turns,
                )
            }));
        }

        let mut all = Vec::new();
        let mut total_ff = 0usize;
        for handle in handles {
            let (worker_res, worker_ff) = handle
                .join()
                .map_err(|_| anyhow::anyhow!("Mutation worker thread panicked"))??;
            all.extend(worker_res);
            total_ff += worker_ff;
        }
        Ok((all, total_ff))
    })
}

/// Lets the workers run their tests side by side, or one alone.
///
/// A suite that binds a fixed port passes alone and fails beside a copy of
/// itself. That says nothing of the mutant (1.0.0-rc.6 audit: it counted as
/// killed), so what fails over a port in use is run again alone.
struct Turns {
    workers: usize,
    /// Read by the runs that share the machine, written by one alone.
    lock: RwLock<()>,
    /// Set once two copies of the suite are known to be in each other's way.
    one_by_one: AtomicBool,
}

impl Turns {
    fn new(workers: usize) -> Self {
        Self {
            workers,
            lock: RwLock::new(()),
            one_by_one: AtomicBool::new(workers < 2),
        }
    }

    fn shared<T>(&self, run: impl FnOnce() -> T) -> T {
        if self.one_by_one.load(Ordering::SeqCst) {
            return self.alone(run);
        }
        let _turn = self.lock.read().unwrap_or_else(|e| e.into_inner());
        run()
    }

    fn alone<T>(&self, run: impl FnOnce() -> T) -> T {
        let _turn = self.lock.write().unwrap_or_else(|e| e.into_inner());
        run()
    }
}

/// Whether a run that failed says that a port was taken.
fn says_port_in_use(run: &crate::runner::CommandExecution) -> bool {
    static PORT_IN_USE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)eaddrinuse|address (?:is )?(?:already )?in use|only one usage of each socket address|\bport\b.{0,40}\b(?:in use|already (?:allocated|bound|taken))",
        )
        .expect("valid regex")
    });
    !run.passed && run.output().iter().any(|t| PORT_IN_USE.is_match(t))
}

#[allow(clippy::too_many_arguments)]
fn run_worker_bucket(
    mutants: Vec<Mutant>,
    workspace_root: &Path,
    target_dir: Option<&Path>,
    tree: &mut Tree,
    test_command: &str,
    policy: &ExecutionPolicy,
    per_file_tests: &BTreeMap<String, Vec<String>>,
    turns: &Turns,
) -> Result<(Vec<MutantResult>, usize)> {
    let extra_env: Vec<(&str, &Path)> = match target_dir {
        Some(t) => vec![("CARGO_TARGET_DIR", t)],
        None => Vec::new(),
    };

    // Validate baseline execution inside EVERY worker workspace before mutating code.
    let run = |command: &str, timeout: Duration| {
        run_command_with_policy(command, workspace_root, policy, Some(timeout), &extra_env)
    };
    let baseline_timeout = Duration::from_secs(120).min(policy.timeout);
    let mut baseline = turns.shared(|| run(test_command, baseline_timeout))?;
    if turns.workers > 1 && says_port_in_use(&baseline) {
        tree.reset(None)?;
        baseline = turns.alone(|| run(test_command, baseline_timeout))?;
        if baseline.passed && !turns.one_by_one.swap(true, Ordering::SeqCst) {
            eprintln!(
                "note: the tests need a port that only one run at a time can have, so the mutants are tested one by one (as with --jobs 1)"
            );
        }
    }
    // Exits 0, and its runner counts failures.
    let says_failed = |command: &str, e: &crate::runner::CommandExecution| {
        e.passed.then(|| e.says_failed(command)).flatten()
    };
    if let Some(failed) = says_failed(test_command, &baseline) {
        anyhow::bail!(
            "The test command exited 0 inside the mutation workspace, but {failed}. A mutant cannot be told from that: let the command end with the exit code of its runner"
        );
    }
    if !baseline.passed || baseline.zero_tests_detected {
        let out_tail: String = baseline
            .stdout
            .lines()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let advice = if says_port_in_use(&baseline) {
            "\nA port the tests need is in use, also when they run alone: stop the program that holds it, or let the tests ask for a free port (port 0)."
        } else if turns.workers > 1 && !baseline.zero_tests_detected {
            "\nSeveral copies of the tests ran at the same time. If they share something outside the project, such as a database, a port or a file in a fixed place, run with `--jobs 1`."
        } else {
            ""
        };
        anyhow::bail!(
            "Baseline test suite failed or ran 0 tests inside mutation workspace (exit {}, zero_tests={}): {}\n{}{advice}",
            baseline.exit_code,
            baseline.zero_tests_detected,
            baseline.stderr,
            out_tail
        );
    }
    tree.reset(None)?;

    let mutant_timeout = Duration::from_millis(
        (baseline.duration_ms.saturating_mul(4))
            .max(15_000)
            .min(policy.timeout.as_millis() as u64),
    );

    // A runner that counts its tests when they pass names what failed, too. If
    // it does not, something else ended the run (`os._exit(1)` in a
    // `conftest.py` that knows the hash of the source), and no test saw the
    // mutant. A quiet runner never says: its exit code is all there is.
    let tells = crate::run_outcome::has_sum(&baseline.failures);
    let [out, err] = baseline.output();
    let known = crate::run_outcome::errors_in(out, err).chain(refusals_in(out, err));
    let known: BTreeSet<String> = known.map(str::to_string).collect();
    let is_told = |e: &crate::runner::CommandExecution| {
        let [out, err] = e.output();
        !tells || e.by_signal || crate::run_outcome::names_a_failure(out, err, &known)
    };

    // The outcome of one command for the mutant that is in place now. A kill
    // over a port in use is one only if, alone, the code as it is passes and
    // the mutant still fails: then the port was free, and the tests are about
    // ports themselves.
    let judge = |tree: &mut Tree, command: &str, file: &Path, mutated: &[u8]| {
        let status = |e: &crate::runner::CommandExecution| {
            let status = classify_execution(
                e.timed_out,
                e.passed && says_failed(command, e).is_none(),
                e.zero_tests_detected,
                e.exit_code,
                e.output()[0],
                e.output()[1],
            );
            match status {
                MutantStatus::Killed if !is_told(e) => {
                    let [out, err] = e.output();
                    match refusals_in(out, err).any(|line| !known.contains(line)) {
                        true => MutantStatus::CompileError,
                        false => MutantStatus::InfraError,
                    }
                }
                status => status,
            }
        };
        let first = turns.shared(|| run(command, mutant_timeout))?;
        let found = (status(&first), first.duration_ms);
        if found.0 != MutantStatus::Killed || !says_port_in_use(&first) {
            return anyhow::Ok(found);
        }
        turns.alone(|| {
            tree.reset(None)?;
            let as_it_is = run(command, mutant_timeout)?;
            tree.reset(None)?;
            write_contained(workspace_root, file, mutated)?;
            let mut ms = found.1 + as_it_is.duration_ms;
            if !as_it_is.passed {
                return Ok((MutantStatus::InfraError, ms));
            }
            let again = run(command, mutant_timeout)?;
            ms += again.duration_ms;
            if !says_port_in_use(&again) {
                turns.one_by_one.store(true, Ordering::SeqCst);
            }
            Ok((status(&again), ms))
        })
    };

    let mut out = Vec::with_capacity(mutants.len());
    let mut fast_fail_kills = 0usize;
    for mutant in mutants {
        let target_file = workspace_root.join(&mutant.file);
        let mutated = Path::new(&mutant.file);
        let original_bytes = fs::read(&target_file)
            .with_context(|| format!("Missing mutant target file {}", target_file.display()))?;

        let mutated_bytes = apply_mutant(&original_bytes, &mutant)?;
        write_contained(workspace_root, &target_file, &mutated_bytes)?;

        // Stage 1: fast-fail against covering per-test targets when known; fallback to Stage 2 full suite.
        let mut final_status = None;
        let mut total_ms = 0u64;
        if let Some(tests_for_file) = per_file_tests.get(&mutant.file) {
            for t_name in tests_for_file.iter().take(3) {
                let stage1_cmd = format!("cargo test {t_name}");
                let (s1, ms) = judge(tree, &stage1_cmd, &target_file, &mutated_bytes)?;
                total_ms += ms;
                if s1 == MutantStatus::Killed {
                    fast_fail_kills += 1;
                    final_status = Some(MutantStatus::Killed);
                    break;
                }
                tree.reset(Some(mutated))?;
            }
        }

        let (status, duration_ms) = match final_status {
            Some(s) => (s, total_ms),
            None => {
                let (s, ms) = judge(tree, test_command, &target_file, &mutated_bytes)?;
                total_ms += ms;
                (s, total_ms)
            }
        };

        // The next mutant starts from the project as it is: the mutated file,
        // and every file the tests changed, removed or added.
        tree.reset(None)?;

        out.push(MutantResult {
            mutant,
            status,
            duration_ms,
        });
    }
    Ok((out, fast_fail_kills))
}

/// Classifies a single mutant run outcome without inflating kills with timeouts or infra errors.
pub fn classify_execution(
    timed_out: bool,
    passed: bool,
    zero_tests_detected: bool,
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> MutantStatus {
    if timed_out {
        MutantStatus::Timeout
    } else if zero_tests_detected {
        MutantStatus::InfraError
    } else if passed {
        MutantStatus::Survived
    } else if looks_like_compile_error(stdout, stderr) {
        MutantStatus::CompileError
    } else if looks_like_infra_error(exit_code, stdout, stderr) {
        MutantStatus::InfraError
    } else {
        MutantStatus::Killed
    }
}

fn apply_mutant(original: &[u8], mutant: &Mutant) -> Result<Vec<u8>> {
    if mutant.end_byte > original.len() || mutant.start_byte > mutant.end_byte {
        anyhow::bail!("Mutant byte range out of bounds for {}", mutant.file);
    }
    let mut out = Vec::with_capacity(original.len() + mutant.replacement.len());
    out.extend_from_slice(&original[..mutant.start_byte]);
    out.extend_from_slice(mutant.replacement.as_bytes());
    out.extend_from_slice(&original[mutant.end_byte..]);
    Ok(out)
}

fn looks_like_compile_error(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}");
    combined.contains("error[E")
        || combined.contains("could not compile")
        || combined.contains("error TS")
        || combined.contains("SyntaxError:")
        || combined.contains("undefined:")
        || combined.contains("cannot use ")
        || combined.contains("cannot find symbol")
        || combined.contains("[ERROR] COMPILATION ERROR")
        || combined.lines().any(is_compile_error_line)
        // `go vet`, `go build` or `go test -c` before the tests: the
        // compiler's lines, with no test that failed.
        || (!combined.contains("--- FAIL:") && combined.lines().any(is_go_compiler_line))
}

/// The lines in which a checker of types or of style says that it refuses the
/// code. It stands beside the tests (`mypy . && pytest`), and what it refuses
/// is as good as what does not compile, if no test failed.
fn refusals_in<'a>(stdout: &'a str, stderr: &'a str) -> impl Iterator<Item = &'a str> {
    static FORM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            // mypy; pyright: `/x/a.py:2:12 - error: Operator "-" …`
            r"^\S+\.\w+:\d+(?::\d+)?(?:: | - )error: \S",
            // ruff and flake8, and ruff, Biome and mypy at the end.
            r"|^\S+\.\w+:\d+:\d+: [A-Z]{1,4}\d{2,5}:? \S|^Found [1-9]\d* errors?\b",
            // ESLint: `✖ 1 problem (1 error, 0 warnings)`
            r"|^✖ \d+ problems? \([1-9]\d* errors?, ",
        ))
        .expect("a constant pattern")
    });
    let lines = stdout.lines().chain(stderr.lines()).map(str::trim);
    lines.filter(|line| FORM.is_match(line))
}

/// `./name.go:4:9: invalid operation: …`, also after `vet: `. What a test
/// logs is indented and has no column.
fn is_go_compiler_line(line: &str) -> bool {
    static FORM: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(vet: )?\S+\.go:\d+:\d+: \S").expect("a constant pattern")
    });
    FORM.is_match(line)
}

/// A line in which a build tool says that the code did not compile, in the
/// form the tool prints it: a test that fails with such text in its own
/// message is a kill.
fn is_compile_error_line(line: &str) -> bool {
    use std::sync::LazyLock;
    static FORMS: LazyLock<Vec<regex::Regex>> = LazyLock::new(|| {
        [
            // `go test`, also for what its `go vet` refuses; the second is
            // `go test -json`.
            r"^FAIL\s+\S+ \[(build|setup) failed\]\s*$",
            r#"^\{.*("Output":"FAIL\\t[^"]* \[(build|setup) failed\]\\n"|"FailedBuild":")"#,
            // Gradle: `Execution failed for task ':app:compileKotlin'.`
            r"^\s*>?\s*Execution failed for task '[^']*:compile\w*'",
            // javac and kotlinc, alone or through Ant.
            r"^(\s*\[javac\]\s+)?\S.*\.(java|kts?|scala):\d+(:\d+)?: error: ",
            r"^e: \S.*\.kts?\b.*\d+[:,]\s?\d+",
            // The .NET compilers, through MSBuild.
            r"\(\d+,\d+\): error (CS|BC|FS)\d+: ",
            // Bazel.
            r"^//\S+\s+FAILED TO BUILD\s*$",
        ]
        .iter()
        .map(|p| regex::Regex::new(p).expect("a constant pattern"))
        .collect()
    });
    FORMS.iter().any(|f| f.is_match(line))
}

fn has_test_failure_signal(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}");
    combined.contains("test result: FAILED.")
        || combined.contains("panicked at")
        || combined.contains("assertion failed")
        || combined.contains("assertion `")
        || combined.contains("--- FAIL:")
        || combined.contains("AssertionError")
        || combined.contains("FAIL ")
        || combined.contains("FAILED (")
        || combined.contains("Failures:")
}

fn looks_like_infra_error(exit_code: i32, stdout: &str, stderr: &str) -> bool {
    if exit_code == 126 || exit_code == 127 {
        return true;
    }
    if has_test_failure_signal(stdout, stderr) {
        return false;
    }
    let lower_err = stderr.to_ascii_lowercase();
    lower_err.contains("command not found")
        || lower_err.contains("no such file or directory")
        || lower_err.contains("permission denied")
        || lower_err.contains("failed to lock")
}

fn copy_project_to_workspace(
    src: &Path,
    dst: &Path,
    _config: &CodeProofConfig,
) -> Result<HashSet<PathBuf>> {
    // The files the input tree digest covers: the cached result of a mutant
    // is only as good as the digest is complete.
    let mut initial = HashSet::new();
    let mut links = Vec::new();
    for rel in crate::artifact::project_files(src)? {
        let path = src.join(&rel);
        let target = dst.join(&rel);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let copied = if meta.file_type().is_symlink() {
            links.push(rel);
            continue;
        } else if meta.is_file() && !crate::paths::is_reserved_on_this_platform(&path) {
            // A reserved device name (`con.py`) would open the console on
            // Windows: such a file cannot be read, so it is not copied.
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&path, &target)?;
            true
        } else {
            false
        };
        if copied {
            initial.extend(rel.ancestors().map(Path::to_path_buf));
        }
    }
    // Directories without files, which a test may expect to exist.
    let excludes = build_exclude_globset(&crate::config::default_excludes())?;
    let walker = WalkBuilder::new(src)
        .hidden(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .build();
    for entry in walker.flatten() {
        let Ok(rel) = entry.path().strip_prefix(src) else {
            continue;
        };
        let name = rel.to_string_lossy().replace('\\', "/");
        if entry.file_type().is_some_and(|t| t.is_dir())
            && !name.is_empty()
            && name != ".git"
            && !name.starts_with(".git/")
            && !excludes.is_match(&name)
        {
            fs::create_dir_all(dst.join(rel))?;
            initial.insert(rel.to_path_buf());
        }
    }
    // Never dereference: a link such as `key -> ~/.ssh/id_rsa` would copy
    // host files into the sandbox. Recreate links that stay inside the
    // project; drop everything else. They come last, and again while any
    // was made, as each is checked against what it leads to in the copy.
    loop {
        let before = links.len();
        let mut left = Vec::new();
        for rel in links {
            if copy_contained_symlink(src, &src.join(&rel), &dst.join(&rel))? {
                initial.extend(rel.ancestors().map(Path::to_path_buf));
            } else {
                left.push(rel);
            }
        }
        if left.is_empty() || left.len() == before {
            break;
        }
        links = left;
    }
    Ok(initial)
}

/// Copies the entries `names` of `src`, itself such a copy, to `dst`. Which
/// files are the project's was settled when `src` was made: it is no
/// repository, so git cannot say again what is tracked there.
fn copy_entries(src: &Path, dst: &Path, names: &HashSet<PathBuf>) -> Result<()> {
    let sorted: std::collections::BTreeSet<&PathBuf> = names.iter().collect();
    for rel in sorted {
        if rel.as_os_str().is_empty() {
            continue;
        }
        let (from, to) = (src.join(rel), dst.join(rel));
        let kind = fs::symlink_metadata(&from)?.file_type();
        if kind.is_dir() {
            fs::create_dir(&to)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&from)?, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Recreates `link` at `target` only when it resolves to a path inside `src_root`.
/// Returns whether the link was recreated.
fn copy_contained_symlink(src_root: &Path, link: &Path, target: &Path) -> Result<bool> {
    let Ok(resolved) = link.canonical() else {
        return Ok(false);
    };
    let root = src_root
        .canonical()
        .unwrap_or_else(|_| src_root.to_path_buf());
    if !crate::paths::is_inside(&root, &resolved) {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        let link_text = fs::read_link(link)?;
        if link_text.is_absolute() {
            // An absolute link would point back at the original tree from the copy.
            return Ok(false);
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        std::os::unix::fs::symlink(&link_text, target)?;
        // Re-validate in the sandbox: the copy must resolve inside the copy,
        // never back into the original tree or elsewhere on the host.
        let dst_root = sandbox_root_of(target, link, src_root);
        let ok = match (
            target.canonical(),
            dst_root.and_then(|d| d.canonical().ok()),
        ) {
            (Ok(t), Some(d)) => crate::paths::is_inside(&d, &t),
            // A dangling link in the copy is harmless only if it was so in
            // the original too; drop it to be safe.
            _ => false,
        };
        if !ok {
            let _ = fs::remove_file(target);
        }
        Ok(ok)
    }
    #[cfg(not(unix))]
    {
        let _ = target;
        Ok(false)
    }
}

/// The sandbox root for `target`, the copy of `link` (which lies under `src_root`).
#[cfg(unix)]
fn sandbox_root_of(target: &Path, link: &Path, src_root: &Path) -> Option<PathBuf> {
    let depth = link.strip_prefix(src_root).ok()?.components().count();
    let mut root = target.to_path_buf();
    for _ in 0..depth {
        root = root.parent()?.to_path_buf();
    }
    Some(root)
}

/// Writes `bytes` to `file`, which must be a regular file (not a symlink)
/// whose canonical path lies under `root`. The open itself refuses to follow
/// a link (`O_NOFOLLOW`) so a swap between check and write cannot escape.
pub fn write_contained(root: &Path, file: &Path, bytes: &[u8]) -> Result<()> {
    let meta = fs::symlink_metadata(file)
        .with_context(|| format!("mutant target {} is missing", file.display()))?;
    if !meta.file_type().is_file() {
        anyhow::bail!("refusing to write {}: not a regular file", file.display());
    }
    let canon_root = root.canonical()?;
    let canon = file.canonical()?;
    if !crate::paths::is_inside(&canon_root, &canon) {
        anyhow::bail!(
            "refusing to write {}: it resolves outside the workspace",
            file.display()
        );
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        // FILE_FLAG_OPEN_REPARSE_POINT: open a symbolic link or junction
        // itself, never what it points to (the Windows `O_NOFOLLOW`).
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000);
    }
    let mut f = opts
        .open(&canon)
        .with_context(|| format!("opening {} for writing", file.display()))?;
    std::io::Write::write_all(&mut f, bytes)?;
    Ok(())
}

/// A worker's copy of the project, and how each of its entries was when it was
/// last known to be the project's own.
struct Tree {
    root: PathBuf,
    pristine: PathBuf,
    /// Sorted, so that a directory comes before what is in it.
    entries: BTreeMap<PathBuf, Entry>,
    names: HashSet<PathBuf>,
}

#[derive(Clone, PartialEq, Eq)]
enum Entry {
    /// With its mode, on Unix.
    Dir(u32),
    Link(PathBuf),
    File(Stamp),
}

/// What changes when a file is written to, replaced or made read-only. The
/// change time is there for a test that sets the modification time back.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    readonly: bool,
    #[cfg(unix)]
    unix: (u64, u32, i64, i64),
}

fn entry_at(path: &Path) -> Option<Entry> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return fs::read_link(path).ok().map(Entry::Link);
    }
    if meta.is_dir() {
        #[cfg(unix)]
        let mode = std::os::unix::fs::MetadataExt::mode(&meta);
        #[cfg(not(unix))]
        let mode = 0;
        return Some(Entry::Dir(mode));
    }
    if !meta.is_file() {
        return None;
    }
    Some(Entry::File(Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        readonly: meta.permissions().readonly(),
        #[cfg(unix)]
        unix: {
            use std::os::unix::fs::MetadataExt as _;
            (meta.ino(), meta.mode(), meta.ctime(), meta.ctime_nsec())
        },
    }))
}

impl Tree {
    fn of(root: &Path, pristine: &Path, names: HashSet<PathBuf>) -> Self {
        let entries = names
            .iter()
            .filter(|rel| !rel.as_os_str().is_empty())
            .filter_map(|rel| Some((rel.clone(), entry_at(&root.join(rel))?)))
            .collect();
        Self {
            root: root.to_path_buf(),
            pristine: pristine.to_path_buf(),
            entries,
            names,
        }
    }

    /// Makes the copy the project again, except for `mutated`: what a run
    /// added goes, and what it changed or removed comes back. A test that
    /// left a tracked file changed would otherwise fail for every mutant
    /// after it, and each would count as killed.
    fn reset(&mut self, mutated: Option<&Path>) -> Result<()> {
        // First the directories that were closed: nothing in them could be
        // put right.
        #[cfg(unix)]
        for (rel, was) in &self.entries {
            let path = self.root.join(rel);
            if let (Entry::Dir(mode), Some(Entry::Dir(is))) = (was, entry_at(&path))
                && *mode != is
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&path, fs::Permissions::from_mode(*mode))?;
            }
        }
        remove_what_a_run_added(&self.root, &self.names);
        for (rel, was) in &mut self.entries {
            if mutated == Some(rel.as_path()) {
                continue;
            }
            let path = self.root.join(rel);
            let is = entry_at(&path);
            if is.as_ref() == Some(&*was) {
                continue;
            }
            put_back(&path, &self.pristine.join(rel), was, is.as_ref())
                .with_context(|| format!("restoring {} after a test run", rel.display()))?;
            if let Some(now) = entry_at(&path) {
                *was = now;
            }
        }
        Ok(())
    }
}

fn put_back(path: &Path, from: &Path, was: &Entry, is: Option<&Entry>) -> Result<()> {
    if matches!(is, Some(Entry::Dir(_))) {
        crate::confined::remove_tree(path);
    } else if fs::symlink_metadata(path).is_ok() {
        fs::remove_file(path)?;
    }
    match was {
        Entry::Dir(_) => {
            fs::create_dir(path)?;
            fs::set_permissions(path, fs::metadata(from)?.permissions())?;
        }
        Entry::File(_) => {
            // A new modification time: a build tool has to see the change.
            fs::write(path, fs::read(from)?)?;
            fs::set_permissions(path, fs::metadata(from)?.permissions())?;
        }
        Entry::Link(target) => {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, path)?;
            #[cfg(not(unix))]
            let _ = target;
        }
    }
    Ok(())
}

/// Removes everything below `root` that is not one of `names`, whatever an
/// ignore file says of it. Links are removed, never followed.
fn remove_what_a_run_added(root: &Path, names: &HashSet<PathBuf>) {
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            let own = path.strip_prefix(root).is_ok_and(|rel| names.contains(rel));
            match (own, is_dir) {
                (true, true) => open.push(path),
                (true, false) => {}
                (false, true) => crate::confined::remove_tree(&path),
                (false, false) => {
                    // A link to a directory is a directory to Windows.
                    if fs::remove_file(&path).is_err() {
                        let _ = fs::remove_dir(&path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_execution_treats_failing_test_with_enoent_text_as_killed() {
        let status = classify_execution(
            false,
            false,
            false,
            101,
            "test cache::tests::corrupt_fallback ... FAILED\n\nfailures:\n---- cache::tests::corrupt_fallback stdout ----\nassertion failed: No such file or directory\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored\n",
            "error: test failed, to rerun pass `--lib`\n",
        );
        assert_eq!(status, MutantStatus::Killed);

        let infra = classify_execution(
            false,
            false,
            false,
            127,
            "",
            "sh: cargo: command not found\n",
        );
        assert_eq!(infra, MutantStatus::InfraError);
    }
}
