//! Command-line handlers for the acceptance layer (`evidence`, `gate`,
//! `approve`, `check-decision`, `api`).

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use codeproof::accept::evidence::load_any_report;
use codeproof::accept::gate::{
    self, Approval, Decision, GateOptions, changed_paths_since, changes_digest, render_decision,
};
use codeproof::accept::intelos::{self, ExportOptions};
use codeproof::accept::policy::Policy;
use codeproof::api::{self, ApiConfig};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum GateFormat {
    Terminal,
    Json,
}

#[derive(Debug, Args)]
pub struct EvidenceArgs {
    /// A CodeProof verification report or an acceptance report
    #[arg(long)]
    pub from: PathBuf,
    /// Write the acceptance report here instead of stdout
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, clap::Subcommand)]
pub enum ExportTarget {
    /// Intelligence OS evidence envelope v1, for `intelos ingest envelope -`
    Intelos(IntelosArgs),
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["from", "decision"])))]
pub struct IntelosArgs {
    /// A verification report or acceptance report → `verification` envelope
    #[arg(long)]
    pub from: Option<PathBuf>,
    /// A gate decision record → `release_policy` envelope
    #[arg(long)]
    pub decision: Option<PathBuf>,
    /// Envelope subject (default: derived from the report: `<project>`,
    /// `<task>/<model>`, `agent:<name>`, `release:<name>@<version>`)
    #[arg(long)]
    pub subject: Option<String>,
    /// Task name for a model subject
    #[arg(long)]
    pub task: Option<String>,
    /// Repository whose HEAD the evidence is bound to (`binds.git`)
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// Additional file the verdict depends on (`binds.files`); repeatable
    #[arg(long = "bind")]
    pub bind: Vec<PathBuf>,
    /// Public key the decision signature must verify against
    #[arg(long, requires = "decision")]
    pub verify_key: Option<PathBuf>,
    /// Write the envelope here instead of stdout
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct GateArgs {
    /// Release policy TOML
    #[arg(long)]
    pub policy: PathBuf,
    /// Evidence reports (acceptance reports or verification reports); repeatable
    #[arg(long = "report", required = true)]
    pub reports: Vec<PathBuf>,
    /// Digest the pipeline pinned for the policy (`sha256:<hex>`); a policy
    /// whose bytes differ blocks. Also read from CODEPROOF_POLICY_DIGEST.
    #[arg(long, env = "CODEPROOF_POLICY_DIGEST")]
    pub policy_digest: Option<String>,
    /// Repository of the change under evaluation (for --diff)
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Base ref of the change; changed files are checked against [protect]
    #[arg(long, conflicts_with = "changed_files")]
    pub diff: Option<String>,
    /// File listing changed repository paths, one per line
    #[arg(long)]
    pub changed_files: Option<PathBuf>,
    /// Signed approval for protected-path changes (from `codeproof approve`)
    #[arg(long, requires = "approver_key")]
    pub approval: Option<PathBuf>,
    /// Public key that must have signed the approval
    #[arg(long)]
    pub approver_key: Option<PathBuf>,
    /// Sign the decision record with this Ed25519 private key
    #[arg(long)]
    pub sign_key: Option<PathBuf>,
    /// Write the decision record JSON here
    #[arg(long)]
    pub decision_out: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = GateFormat::Terminal)]
    pub format: GateFormat,
}

#[derive(Debug, Args)]
pub struct ApproveArgs {
    /// Policy the approval applies to
    #[arg(long)]
    pub policy: PathBuf,
    /// Repository of the change
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Base ref of the change: approves the protected paths it modifies
    #[arg(long)]
    pub diff: String,
    /// Name of the approver recorded in the approval
    #[arg(long)]
    pub approved_by: String,
    /// Approver's Ed25519 private key (must not be the gate's signing key)
    #[arg(long)]
    pub sign_key: PathBuf,
    #[arg(long)]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub struct CheckDecisionArgs {
    /// Decision record JSON written by `gate --decision-out`
    pub decision: PathBuf,
    /// Public key the decision must be signed with
    #[arg(long)]
    pub verify_key: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ApiArgs {
    /// Allow requests that run repository commands (verify with tests)
    #[arg(long)]
    pub allow_exec: bool,
}

fn write_or_print(content: &str, output: Option<&Path>) -> Result<()> {
    match output {
        Some(p) => {
            if let Some(parent) = p.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(p, content).with_context(|| format!("Failed to write {}", p.display()))
        }
        None => {
            print!("{content}");
            Ok(())
        }
    }
}

pub fn run_evidence(a: EvidenceArgs) -> Result<ExitCode> {
    let report = load_any_report(&a.from)?;
    write_or_print(&format!("{}\n", report.to_json()?), a.output.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

fn repo_relative(repo: &Path, file: &Path) -> Option<String> {
    let repo = repo.canonicalize().ok()?;
    let file = file.canonicalize().ok()?;
    file.strip_prefix(&repo)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}

pub fn run_gate(a: GateArgs) -> Result<ExitCode> {
    let policy = Policy::load(&a.policy)?;
    let reports = a
        .reports
        .iter()
        .map(|r| load_any_report(r))
        .collect::<Result<Vec<_>>>()?;
    let changed_paths = match (&a.diff, &a.changed_files) {
        (Some(base), _) => Some(changed_paths_since(&a.repo, base)?),
        (None, Some(f)) => Some(
            fs::read_to_string(f)
                .with_context(|| format!("Failed to read {}", f.display()))?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect(),
        ),
        (None, None) => None,
    };
    let approval = match &a.approval {
        Some(p) => Some(api::read_approval(p)?),
        None => None,
    };
    let mut decision = gate::decide(
        &policy,
        &reports,
        &GateOptions {
            expected_policy_digest: a.policy_digest.clone(),
            changed_paths,
            policy_repo_path: repo_relative(&a.repo, &a.policy),
            approval,
            approver_key: a.approver_key.clone(),
        },
    )?;
    if let Some(key) = &a.sign_key {
        decision.sign(key)?;
    }
    let json = serde_json::to_string_pretty(&decision)?;
    if let Some(out) = &a.decision_out {
        write_or_print(&format!("{json}\n"), Some(out))?;
    }
    match a.format {
        GateFormat::Terminal => print!("{}", render_decision(&decision)),
        GateFormat::Json => println!("{json}"),
    }
    Ok(ExitCode::from(decision.outcome.exit_code()))
}

pub fn run_approve(a: ApproveArgs) -> Result<ExitCode> {
    let policy = Policy::load(&a.policy)?;
    let changed = changed_paths_since(&a.repo, &a.diff)?;
    let mut set = globset::GlobSetBuilder::new();
    for p in &policy.policy.protect.paths {
        set.add(globset::Glob::new(p)?);
    }
    let set = set.build()?;
    let policy_rel = repo_relative(&a.repo, &a.policy);
    let hits: Vec<String> = changed
        .into_iter()
        .filter(|c| set.is_match(c) || policy_rel.as_deref() == Some(c.as_str()))
        .collect();
    if hits.is_empty() {
        anyhow::bail!("the change does not modify any protected path; nothing to approve");
    }
    let cd = changes_digest(&hits);
    let msg = Approval::message(&policy.digest, &cd);
    let (key_id, sig) = codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &a.sign_key)?;
    let approval = Approval {
        policy_digest: policy.digest.clone(),
        changes_digest: cd,
        approved_by: a.approved_by,
        key_id,
        signature_hex: sig,
    };
    write_or_print(
        &format!("{}\n", serde_json::to_string_pretty(&approval)?),
        Some(&a.output),
    )?;
    eprintln!(
        "Approved {} protected change(s): {}",
        hits.len(),
        hits.join(", ")
    );
    Ok(ExitCode::SUCCESS)
}

pub fn run_check_decision(a: CheckDecisionArgs) -> Result<ExitCode> {
    let raw = fs::read_to_string(&a.decision)
        .with_context(|| format!("Failed to read {}", a.decision.display()))?;
    let d: Decision = serde_json::from_str(&raw)
        .with_context(|| format!("{} is not a decision record", a.decision.display()))?;
    let ok = d.verify(a.verify_key.as_deref())?;
    if ok {
        println!(
            "Decision record intact{}: {} ({})",
            if a.verify_key.is_some() {
                " and signed by the given key"
            } else {
                ""
            },
            d.outcome.label(),
            d.decision_digest
        );
        Ok(ExitCode::from(d.outcome.exit_code()))
    } else {
        println!("Decision record does NOT verify: it was altered or not signed by the given key");
        Ok(ExitCode::from(2))
    }
}

pub fn run_export(t: ExportTarget) -> Result<ExitCode> {
    let ExportTarget::Intelos(a) = t;
    let opts = ExportOptions {
        subject: a.subject,
        task: a.task,
        repo: a.repo,
        bind_files: a.bind,
    };
    let env = match (&a.from, &a.decision) {
        (Some(from), _) => intelos::from_acceptance_report(&load_any_report(from)?, &opts)?,
        (None, Some(path)) => {
            let raw = fs::read_to_string(path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let d: Decision = serde_json::from_str(&raw)
                .with_context(|| format!("{} is not a decision record", path.display()))?;
            intelos::from_decision(&d, a.verify_key.as_deref(), &opts)?
        }
        (None, None) => unreachable!("clap requires --from or --decision"),
    };
    write_or_print(&format!("{}\n", env.to_json()?), a.output.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

pub fn run_api(a: ApiArgs) -> Result<ExitCode> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    api::serve(
        stdin.lock(),
        stdout.lock(),
        &ApiConfig {
            allow_exec: a.allow_exec,
        },
    )?;
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// eval
// ---------------------------------------------------------------------------

use codeproof::accept::eval::{agent, dataset, judge, model};
use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict};

#[derive(Debug, clap::Subcommand)]
pub enum EvalCommand {
    /// Score a model's predictions on a dataset (statistical evidence, Wilson interval)
    Model(EvalModelArgs),
    /// Compare a candidate model with a baseline on the same dataset (paired)
    Compare(EvalCompareArgs),
    /// Check recorded agent runs against contracts (observed evidence)
    Agent(EvalAgentArgs),
    /// Check a dataset's integrity, provenance and contamination
    Dataset(EvalDatasetArgs),
    /// Calibrate an LLM judge against human labels and build a review queue
    Judge(EvalJudgeArgs),
    /// Score repeated trials of one model (one predictions file per trial)
    Trials(EvalTrialsArgs),
    /// How many items a proportion needs for a given interval half-width
    SampleSize(SampleSizeArgs),
}

#[derive(Debug, Args)]
pub struct EvalTrialsArgs {
    #[command(flatten)]
    pub id: ModelIdArgs,
    #[arg(long)]
    pub dataset: PathBuf,
    /// One predictions JSONL per trial; repeat the flag (at least 2)
    #[arg(long = "predictions", required = true, num_args = 1)]
    pub predictions: Vec<PathBuf>,
    #[arg(long, value_enum, default_value = "exact")]
    pub scorer: model::Scorer,
    #[arg(long, default_value_t = 0.0)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95)]
    pub confidence: f64,
    #[arg(long, requires = "min_samples")]
    pub min_score: Option<f64>,
    #[arg(long, requires = "min_score")]
    pub min_samples: Option<usize>,
    /// Bootstrap seed (recorded in the report)
    #[arg(long, default_value_t = 0x000c_0de9_f00f)]
    pub seed: u64,
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct SampleSizeArgs {
    /// Expected proportion (use 0.5 when unknown: the most conservative)
    #[arg(long, default_value_t = 0.5)]
    pub p: f64,
    /// Largest acceptable half-width of the interval
    #[arg(long)]
    pub margin: f64,
    #[arg(long, default_value_t = 0.95)]
    pub confidence: f64,
}

#[derive(Debug, Args)]
pub struct EvalJudgeArgs {
    /// Subject the judge evaluated (a model or system name)
    #[arg(long)]
    pub subject: String,
    /// Judge name, used in check ids (`judge.<name>.*`)
    #[arg(long)]
    pub name: String,
    /// The judge's labels: JSONL with `id` and `label`
    #[arg(long)]
    pub judge: PathBuf,
    /// Human labels: JSONL with `id`, `label` and `reviewer`
    #[arg(long)]
    pub human: PathBuf,
    /// The judge model (recorded)
    #[arg(long)]
    pub model: Option<String>,
    /// The rubric file (its digest is recorded)
    #[arg(long)]
    pub rubric: Option<PathBuf>,
    /// The judge prompt file (its digest is recorded)
    #[arg(long)]
    pub prompt: Option<PathBuf>,
    /// The label that counts as a pass
    #[arg(long, default_value = "pass")]
    pub pass_label: String,
    /// Required judge–human agreement (Cohen's κ)
    #[arg(long)]
    pub min_agreement: Option<f64>,
    /// Write the review queue (JSONL) here
    #[arg(long)]
    pub queue: Option<PathBuf>,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ModelIdArgs {
    /// Model name
    #[arg(long)]
    pub model: String,
    /// Model version
    #[arg(long)]
    pub model_version: Option<String>,
    /// File whose SHA-256 identifies the model (weights or a manifest naming them)
    #[arg(long)]
    pub model_file: Option<PathBuf>,
    /// Model provider, e.g. local-llama
    #[arg(long)]
    pub provider: Option<String>,
    /// Where the model runs: owned, confidential or external
    #[arg(long)]
    pub location: Option<String>,
    /// Task name (the `<task>` in the `<task>/<model>` subject)
    #[arg(long)]
    pub task: String,
    /// Dataset split label, e.g. heldout
    #[arg(long)]
    pub split: Option<String>,
}

#[derive(Debug, Args)]
pub struct EvalModelArgs {
    #[command(flatten)]
    pub id: ModelIdArgs,
    /// Dataset JSONL: {"id", "input", "expected"} per line
    #[arg(long)]
    pub dataset: PathBuf,
    /// Predictions JSONL: {"id", "output", "error"?, "latency_ms"?, "cost_usd"?}
    #[arg(long, required_unless_present = "runner")]
    pub predictions: Option<PathBuf>,
    /// Command that writes predictions: run with `sh -c`, with CODEPROOF_DATASET
    /// and CODEPROOF_PREDICTIONS set
    #[arg(long, conflicts_with = "predictions")]
    pub runner: Option<String>,
    #[arg(long, value_enum, default_value = "exact")]
    pub scorer: model::Scorer,
    /// Absolute tolerance for the numeric scorer
    #[arg(long, default_value_t = 0.0)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95)]
    pub confidence: f64,
    /// Pass only when the interval's lower bound is at least this score
    #[arg(long, requires = "min_samples")]
    pub min_score: Option<f64>,
    /// ...and at least this many items were scored
    #[arg(long, requires = "min_score")]
    pub min_samples: Option<usize>,
    /// Write the acceptance report here instead of stdout
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct EvalCompareArgs {
    #[command(flatten)]
    pub id: ModelIdArgs,
    #[arg(long)]
    pub dataset: PathBuf,
    /// Candidate predictions JSONL
    #[arg(long)]
    pub predictions: PathBuf,
    /// Baseline (production) predictions JSONL on the same dataset
    #[arg(long)]
    pub baseline: PathBuf,
    /// Baseline name, for the report
    #[arg(long, default_value = "baseline")]
    pub baseline_name: String,
    #[arg(long, value_enum, default_value = "exact")]
    pub scorer: model::Scorer,
    #[arg(long, default_value_t = 0.0)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95)]
    pub confidence: f64,
    /// Largest tolerated drop in score, e.g. 0.02
    #[arg(long)]
    pub max_regression: Option<f64>,
    /// Bootstrap seed (results are reproducible for a given seed)
    #[arg(long, default_value_t = 0x000c_0de9_f00f)]
    pub seed: u64,
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct EvalAgentArgs {
    /// Agent contracts TOML
    #[arg(long)]
    pub contracts: PathBuf,
    /// Recorded runs JSONL
    #[arg(long)]
    pub traces: PathBuf,
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct EvalDatasetArgs {
    /// Dataset JSONL
    #[arg(long)]
    pub dataset: PathBuf,
    /// Provenance manifest TOML (name, source, licence, collected, split, sha256)
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    /// Corpus the dataset must not overlap (training data, prompts); repeatable
    #[arg(long = "against")]
    pub against: Vec<PathBuf>,
    /// Word n-gram length for the overlap check
    #[arg(long, default_value_t = 8)]
    pub ngram: usize,
    /// Largest acceptable share of overlapping items
    #[arg(long, default_value_t = 0.0)]
    pub max_overlap: f64,
    #[arg(long)]
    pub output: Option<PathBuf>,
}

fn model_info(id: &ModelIdArgs) -> Result<model::ModelInfo> {
    let digest = match &id.model_file {
        Some(f) => Some(codeproof::accept::evidence::sha256_file(f)?),
        None => None,
    };
    Ok(model::ModelInfo {
        name: id.model.clone(),
        version: id.model_version.clone(),
        digest,
        provider: id.provider.clone(),
        location: id.location.clone(),
        task: id.task.clone(),
        split: id.split.clone(),
    })
}

fn finish(report: &AcceptanceReport, output: Option<&Path>) -> Result<ExitCode> {
    write_or_print(&format!("{}\n", report.to_json()?), output)?;
    for c in &report.checks {
        eprintln!(
            "{:<13} {:<40} {}",
            c.verdict.label(),
            c.id,
            c.reasons.first().map(String::as_str).unwrap_or("")
        );
    }
    eprintln!("verdict: {}", report.verdict.label());
    Ok(ExitCode::from(match report.verdict {
        CheckVerdict::Pass => 0,
        CheckVerdict::Fail => 1,
        CheckVerdict::Inconclusive | CheckVerdict::Info => 3,
    }))
}

pub fn run_eval(cmd: EvalCommand) -> Result<ExitCode> {
    match cmd {
        EvalCommand::Model(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            let (preds_path, runner_completed) = match (&a.predictions, &a.runner) {
                (Some(p), _) => (p.clone(), true),
                (None, Some(cmd)) => {
                    let out = a
                        .output
                        .as_deref()
                        .and_then(Path::parent)
                        .unwrap_or(Path::new("."))
                        .join(format!("{}.predictions.jsonl", a.id.model));
                    let _ = fs::remove_file(&out);
                    let ok = model::run_runner(cmd, &a.dataset, &out)?;
                    if !out.exists() {
                        anyhow::bail!("runner wrote no predictions to {}", out.display());
                    }
                    (out, ok)
                }
                (None, None) => unreachable!("clap requires --predictions or --runner"),
            };
            let preds = model::load_predictions(&preds_path)?;
            let threshold = match (a.min_score, a.min_samples) {
                (Some(min_score), Some(min_samples)) => Some(model::Threshold {
                    min_score,
                    min_samples,
                }),
                _ => None,
            };
            let report = model::evaluate_model(
                &info,
                &ds,
                &preds,
                &model::ModelEvalOptions {
                    scorer: a.scorer,
                    tolerance: a.tolerance,
                    confidence: a.confidence,
                    threshold,
                    runner_completed,
                },
            );
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Compare(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            let cand = model::load_predictions(&a.predictions)?;
            let base = model::load_predictions(&a.baseline)?;
            let report = model::compare_models(
                &info,
                &ds,
                &cand,
                &base,
                &a.baseline_name,
                &model::CompareOptions {
                    scorer: a.scorer,
                    tolerance: a.tolerance,
                    confidence: a.confidence,
                    max_regression: a.max_regression,
                    seed: a.seed,
                    ..Default::default()
                },
            );
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Agent(a) => {
            let contracts = agent::AgentContracts::load(&a.contracts)?;
            let traces = agent::load_traces(&a.traces)?;
            let report = agent::evaluate_agent(&contracts, &traces)?;
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Dataset(a) => {
            let manifest = match &a.manifest {
                Some(p) => Some((p.as_path(), dataset::load_manifest(p)?)),
                None => None,
            };
            let report = dataset::check_dataset(
                &a.dataset,
                manifest.as_ref().map(|(p, m)| (*p, m)),
                &dataset::DatasetCheckOptions {
                    corpora: a.against,
                    ngram: a.ngram,
                    max_overlap: a.max_overlap,
                },
            )?;
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Trials(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            let trials = a
                .predictions
                .iter()
                .map(|p| model::load_predictions(p))
                .collect::<Result<Vec<_>>>()?;
            let threshold = match (a.min_score, a.min_samples) {
                (Some(min_score), Some(min_samples)) => Some(model::Threshold {
                    min_score,
                    min_samples,
                }),
                _ => None,
            };
            let report = model::evaluate_trials(
                &info,
                &ds,
                &trials,
                &model::TrialOptions {
                    scorer: a.scorer,
                    tolerance: a.tolerance,
                    confidence: a.confidence,
                    threshold,
                    seed: a.seed,
                    ..Default::default()
                },
            );
            finish(&report, a.output.as_deref())
        }
        EvalCommand::SampleSize(a) => {
            if !(a.margin > 0.0 && a.margin < 1.0) || !(0.0..=1.0).contains(&a.p) {
                anyhow::bail!("--margin must be in (0, 1) and --p in [0, 1]");
            }
            let n = codeproof::accept::stats::required_sample_size(a.p, a.margin, a.confidence);
            println!("{n}");
            eprintln!(
                "{n} independent items give a {:.0}% interval of about ±{} at p = {} (normal approximation; Wilson is close for p away from 0 and 1)",
                a.confidence * 100.0,
                a.margin,
                a.p
            );
            Ok(ExitCode::SUCCESS)
        }
        EvalCommand::Judge(a) => {
            let digest = |p: &Option<PathBuf>| -> Result<Option<String>> {
                p.as_ref()
                    .map(|p| {
                        fs::read(p)
                            .map(|b| codeproof::accept::evidence::sha256_hex(&b))
                            .with_context(|| format!("Failed to read {}", p.display()))
                    })
                    .transpose()
            };
            let (judge, jd) = judge::load_labels(&a.judge)?;
            let (human, hd) = judge::load_labels(&a.human)?;
            let out = judge::calibrate(
                &a.subject,
                &judge::JudgeConfig {
                    name: a.name,
                    model: a.model,
                    rubric_sha256: digest(&a.rubric)?,
                    prompt_sha256: digest(&a.prompt)?,
                    pass_label: a.pass_label,
                    min_agreement: a.min_agreement,
                },
                &judge,
                &jd,
                &human,
                &hd,
            )?;
            if let Some(q) = &a.queue {
                let mut text = String::new();
                for item in &out.queue {
                    text.push_str(&serde_json::to_string(item)?);
                    text.push('\n');
                }
                fs::write(q, text).with_context(|| format!("Failed to write {}", q.display()))?;
                eprintln!(
                    "review queue: {} item(s) in {}",
                    out.queue.len(),
                    q.display()
                );
            }
            finish(&out.report, a.output.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------

use codeproof::accept::import::aegisq;

#[derive(Debug, clap::Subcommand)]
pub enum ImportSource {
    /// AegisQ scan, probe, policy-check, bench or diff JSON (cryptographic
    /// inventory and post-quantum readiness)
    Aegisq(AegisqArgs),
}

#[derive(Debug, Args)]
pub struct AegisqArgs {
    /// The AegisQ JSON file
    pub file: PathBuf,
    /// Which scan findings get their own (info) check
    #[arg(long, value_enum, default_value_t = aegisq::PerFinding::Actionable)]
    pub per_finding: aegisq::PerFinding,
    /// Results generated more than this many days ago are inconclusive
    #[arg(long)]
    pub max_age_days: Option<u64>,
    /// Treat syntax fallbacks in the scan as partial coverage
    #[arg(long)]
    pub strict: bool,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

pub fn run_import(src: ImportSource) -> Result<ExitCode> {
    let ImportSource::Aegisq(a) = src;
    let report = aegisq::import(
        &a.file,
        &aegisq::ImportOptions {
            per_finding: a.per_finding,
            max_age_days: a.max_age_days,
            strict: a.strict,
        },
    )?;
    let code = finish(&report, a.output.as_deref())?;
    // An inventory (every check `info`) is a successful import, not an
    // inconclusive one: release policies decide on its counts.
    if report
        .checks
        .iter()
        .all(|c| c.verdict == CheckVerdict::Info)
    {
        return Ok(ExitCode::SUCCESS);
    }
    Ok(code)
}

// ---------------------------------------------------------------------------
// remote
// ---------------------------------------------------------------------------

use codeproof::accept::remote;

#[derive(Debug, Args)]
pub struct RemoteArgs {
    /// Project root (a git repository; its HEAD is what runs remotely)
    #[arg(default_value = ".")]
    pub root: PathBuf,
    /// Test command (default: `project.test_command` in codeproof.toml)
    #[arg(long)]
    pub command: Option<String>,
    /// Worker tag the job requires; use a dedicated, operator-controlled class
    #[arg(long, default_value = "codeproof")]
    pub require: String,
    /// Per-task timeout on the worker, in seconds
    #[arg(long, default_value_t = 1800)]
    pub timeout: u64,
    /// Outer deadline for the whole run, in seconds; the job is cancelled on expiry
    #[arg(long, default_value_t = 3600)]
    pub deadline: u64,
    /// The `cmesh` executable
    #[arg(long, default_value = "cmesh")]
    pub cmesh: PathBuf,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

pub fn run_remote(a: RemoteArgs) -> Result<ExitCode> {
    // The coordinator is configured through the environment only:
    // CMESH_COORDINATOR, CMESH_FINGERPRINT (required) and CMESH_ADMIN_TOKEN.
    let coord = remote::Coordinator::from_env()?;
    let root = a
        .root
        .canonicalize()
        .with_context(|| format!("{} not found", a.root.display()))?;
    let (cfg, _) = codeproof::config::CodeProofConfig::load(&root, None)?;
    let command = a
        .command
        .or(cfg.project.test_command.clone())
        .context("no test command: pass --command or set project.test_command")?;
    let report = remote::run_remote(
        &coord,
        &remote::RemoteOptions {
            root,
            project: cfg.project.name.clone(),
            command,
            require: a.require,
            task_timeout_secs: a.timeout,
            deadline_secs: a.deadline,
            cmesh: a.cmesh,
        },
    )?;
    finish(&report, a.output.as_deref())
}

// ---------------------------------------------------------------------------
// monitor
// ---------------------------------------------------------------------------

use codeproof::accept::monitor;

#[derive(Debug, Args)]
pub struct MonitorArgs {
    /// The baseline acceptance report (e.g. the release evaluation)
    #[arg(long)]
    pub baseline: PathBuf,
    /// The current acceptance report (e.g. an evaluation of sampled production traffic)
    #[arg(long)]
    pub current: PathBuf,
    /// Largest tolerated drop in a proportion metric
    #[arg(long, default_value_t = 0.02)]
    pub max_drop: f64,
    /// Confidence level of the drift intervals
    #[arg(long, default_value_t = 0.95)]
    pub confidence: f64,
    /// Write an incident record here when a regression is confirmed
    #[arg(long)]
    pub incident: Option<PathBuf>,
    /// Write the drift report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

pub fn run_monitor(a: MonitorArgs) -> Result<ExitCode> {
    let digest = |p: &Path| -> Result<String> {
        Ok(format!(
            "sha256:{}",
            codeproof::accept::evidence::sha256_hex(
                &fs::read(p).with_context(|| format!("Failed to read {}", p.display()))?
            )
        ))
    };
    let out = monitor::monitor(
        &load_any_report(&a.baseline)?,
        &load_any_report(&a.current)?,
        &digest(&a.baseline)?,
        &digest(&a.current)?,
        &monitor::MonitorOptions {
            max_drop: a.max_drop,
            confidence: a.confidence,
        },
    );
    if let (Some(path), Some(inc)) = (&a.incident, &out.incident) {
        write_or_print(
            &format!("{}\n", serde_json::to_string_pretty(inc)?),
            Some(path),
        )?;
        eprintln!(
            "incident opened: {} regression(s) in {}",
            inc.regressions.len(),
            path.display()
        );
    }
    finish(&out.report, a.output.as_deref())
}

// ---------------------------------------------------------------------------
// golden
// ---------------------------------------------------------------------------

use codeproof::accept::golden;

#[derive(Debug, clap::Subcommand)]
pub enum GoldenCommand {
    /// Record the SHA-256 of reference files in a lock file
    Lock {
        /// The lock file to write (files are recorded relative to its directory)
        #[arg(long, default_value = "golden.lock")]
        lock: PathBuf,
        /// Name of the golden set (used in check ids)
        #[arg(long)]
        name: String,
        /// Files to lock
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Check reference files against their lock (exit 0 unchanged, 1 changed or missing)
    Check {
        #[arg(long, default_value = "golden.lock")]
        lock: PathBuf,
        /// Write the acceptance report here (default: stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

pub fn run_golden(cmd: GoldenCommand) -> Result<ExitCode> {
    match cmd {
        GoldenCommand::Lock { lock, name, files } => {
            let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
            let l = golden::lock(&lock, &name, &refs)?;
            fs::write(&lock, format!("{}\n", serde_json::to_string_pretty(&l)?))
                .with_context(|| format!("Failed to write {}", lock.display()))?;
            eprintln!(
                "locked {} file(s) in {}; add it and the files to the policy's [protect].paths",
                l.files.len(),
                lock.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        GoldenCommand::Check { lock, output } => finish(&golden::check(&lock)?, output.as_deref()),
    }
}

// ---------------------------------------------------------------------------
// infra
// ---------------------------------------------------------------------------

#[derive(Debug, clap::Subcommand)]
pub enum InfraCommand {
    /// Run health probes from a TOML file (observed evidence about a target)
    Probe {
        /// The probe file
        #[arg(long)]
        probes: PathBuf,
        /// Write the acceptance report here (default: stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

pub fn run_infra(cmd: InfraCommand) -> Result<ExitCode> {
    let InfraCommand::Probe { probes, output } = cmd;
    let (file, digest) = codeproof::accept::infra::load(&probes)?;
    let report = codeproof::accept::infra::run_probes(&file, &digest, &probes)?;
    finish(&report, output.as_deref())
}
