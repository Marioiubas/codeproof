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
