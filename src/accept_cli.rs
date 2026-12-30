//! Command-line handlers for the acceptance layer (`evidence`, `gate`,
//! `approve`, `check-decision`, `api`).

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use codeproof::accept::attest;
use codeproof::accept::evidence::{load_any_report, load_report_checked};
use codeproof::accept::gate::{
    self, Approval, Decision, GateOptions, changed_paths_since, render_decision,
};
use codeproof::accept::intelos::{self, ExportOptions};
use codeproof::accept::limits::Limit;
use codeproof::accept::policy::Policy;
use codeproof::accept::trust::TrustFiles;
use codeproof::accept::{fleet, keys, policy_layers, translog};
use codeproof::api::{self, ApiConfig};
use codeproof::output::write_file;
use codeproof::paths::PathExt as _;
use std::fs;
use std::io::Write as _;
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
    /// Repository of the commit the evidence is for (`binds.git`). When it is
    /// at another commit now, a pass is exported as `inconclusive`
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// Additional file the verdict depends on (`binds.files`); repeatable
    #[arg(long = "bind")]
    pub bind: Vec<PathBuf>,
    /// Public key the decision signature must verify against
    #[arg(long, requires = "decision")]
    pub verify_key: Option<PathBuf>,
    /// Detail version: v1, the only one written since 1.0.0-rc.1 (evidence
    /// kind, claim, interval method, n, adjusted level, vacuity and
    /// integrity per check)
    #[arg(long, default_value = "v1")]
    pub detail: String,
    /// Public key a sealed report's signature is checked against (the
    /// detail's `integrity`)
    #[arg(long, requires = "from")]
    pub evidence_key: Option<PathBuf>,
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
    /// Block, rather than warn, without a pinned policy digest, the changed
    /// paths, or evidence signed by --evidence-key; `strict = true` in the
    /// policy asks for the same. A report about code that cannot be compared
    /// with the gated commit is unresolved; an AegisQ scan, policy check or
    /// diff, and a formal result, have to name it (`import … --commit`)
    #[arg(long)]
    pub strict: bool,
    /// Repository of the change under evaluation. The commit that is checked
    /// out there is the one that is judged and recorded, also with
    /// --changed-files: not a checkout of the base
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Base ref of the change; changed files are checked against [protect]
    #[arg(long, conflicts_with = "changed_files")]
    pub diff: Option<String>,
    /// File listing changed repository paths, one per line or separated by
    /// NUL: write it with `git diff --name-only --no-renames -z BASE`, since
    /// without `--no-renames` git leaves out the old name of a renamed file
    #[arg(long)]
    pub changed_files: Option<PathBuf>,
    /// Signed approval for protected-path changes (from `codeproof approve`)
    #[arg(long, requires = "approver_key")]
    pub approval: Option<PathBuf>,
    /// Public key that must have signed the approval
    #[arg(long)]
    pub approver_key: Option<PathBuf>,
    /// Public key each report's signature is checked against: a report's
    /// seal (or a verification report's proof_hash) signed by it is graded
    /// signed; one signed by another key, or unsigned, is graded sealed. Only
    /// --strict, or a policy with strict or require_signed_evidence, makes a
    /// signature by this key mandatory
    #[arg(long)]
    pub evidence_key: Option<PathBuf>,
    /// Sign the decision record with this Ed25519 private key
    #[arg(long)]
    pub sign_key: Option<PathBuf>,
    /// Write the decision record JSON here
    #[arg(long)]
    pub decision_out: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = GateFormat::Terminal)]
    pub format: GateFormat,
    /// Organisation or team base policy, outermost first; repeatable. The
    /// --policy layer may only tighten them (a loosening is an error)
    #[arg(long = "base-policy")]
    pub base_policies: Vec<PathBuf>,
    /// Public key every base policy must be signed with (`attest sign
    /// --purpose policy-layer`, in `<file>.att.json`), unless
    /// --layer-key-for names one for that layer
    #[arg(long)]
    pub layer_key: Option<PathBuf>,
    /// Key for one policy layer, by the name in its [policy]: NAME=PATH;
    /// repeatable. A team key then cannot sign the org layer
    #[arg(long = "layer-key-for", value_parser = parse_named_path)]
    pub layer_keys: Vec<(String, PathBuf)>,
    /// Lowest serial accepted for a policy layer: NAME=N; repeatable
    #[arg(long = "min-layer-version", value_parser = parse_named_serial)]
    pub min_layer_versions: Vec<(String, u64)>,
    /// Keyring (TOML): every key the gate uses must hold the role for its
    /// use (evidence, approval, decision, log, layer:<name>) and be inside its
    /// validity window
    #[arg(long)]
    pub keyring: Option<PathBuf>,
    /// Key revocation list: the gate refuses to use a revoked key, that of
    /// --log-key included
    #[arg(long)]
    pub revoked: Option<PathBuf>,
    /// Append the decision record to this transparency log. Keys revoked in
    /// the log are refused, and a policy layer older than the newest serial
    /// the log has recorded for it is refused (rollback protection)
    #[arg(long)]
    pub log: Option<PathBuf>,
    /// A signed checkpoint the log must still hold, so a truncated or
    /// replaced log is not taken as the anchor for revocation and rollback
    #[arg(long, requires_all = ["log", "log_key"])]
    pub log_checkpoint: Option<PathBuf>,
    /// Public key the --log-checkpoint must be signed with
    #[arg(long, requires = "log_checkpoint")]
    pub log_key: Option<PathBuf>,
}

fn parse_named_path(s: &str) -> std::result::Result<(String, PathBuf), String> {
    match s.split_once('=') {
        Some((n, p)) if !n.trim().is_empty() && !p.is_empty() => {
            Ok((n.trim().to_string(), PathBuf::from(p)))
        }
        _ => Err(format!("expected NAME=PATH, not {s:?}")),
    }
}

fn parse_named_serial(s: &str) -> std::result::Result<(String, u64), String> {
    match s.split_once('=') {
        Some((n, v)) if !n.trim().is_empty() => v
            .trim()
            .parse::<u64>()
            .map(|v| (n.trim().to_string(), v))
            .map_err(|_| format!("expected NAME=N with N a whole number, not {s:?}")),
        _ => Err(format!("expected NAME=N, not {s:?}")),
    }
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
    /// Hours until the approval expires
    #[arg(long, default_value_t = 168)]
    pub valid_for: u32,
    #[arg(long)]
    pub output: PathBuf,
    /// Base policy layers the gate will use, outermost first; repeatable.
    /// Their protected paths are approved too
    #[arg(long = "base-policy")]
    pub base_policies: Vec<PathBuf>,
    /// Public key every base policy must be signed with, unless
    /// --layer-key-for names one for that layer
    #[arg(long)]
    pub layer_key: Option<PathBuf>,
    /// Key for one policy layer, by the name in its [policy]: NAME=PATH;
    /// repeatable
    #[arg(long = "layer-key-for", value_parser = parse_named_path)]
    pub layer_keys: Vec<(String, PathBuf)>,
}

#[derive(Debug, Args)]
pub struct SealArgs {
    /// Acceptance report JSON to seal
    pub report: PathBuf,
    /// Sign the seal with this Ed25519 private key
    #[arg(long)]
    pub sign_key: Option<PathBuf>,
    /// Write the sealed report here (default: overwrite the input)
    #[arg(long)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CheckDecisionArgs {
    /// Decision record JSON written by `gate --decision-out`
    pub decision: PathBuf,
    /// Public key the decision must be signed with
    #[arg(long)]
    pub verify_key: Option<PathBuf>,
    /// Key revocation list: a decision signed by a revoked key does not verify
    #[arg(long)]
    pub revoked: Option<PathBuf>,
    /// Keyring: each key the decision relies on must hold the role for its
    /// use and have been inside its validity window when the decision was
    /// made
    #[arg(long)]
    pub keyring: Option<PathBuf>,
    /// Transparency log the decision must be recorded in; keys revoked in
    /// the log before the decision was logged make it fail
    #[arg(long)]
    pub log: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ApiArgs {
    /// Allow requests that run repository commands (verify with tests)
    #[arg(long)]
    pub allow_exec: bool,
    /// Serve over HTTP on IP:PORT instead of JSON Lines on stdin
    /// (POST /v1, GET /v1/version)
    #[arg(long)]
    pub listen: Option<String>,
    /// Environment variable holding the bearer token every HTTP request must carry
    #[arg(long, requires = "listen")]
    pub token_env: Option<String>,
    /// Paths in HTTP requests must resolve inside this directory
    #[arg(long, requires = "listen")]
    pub root: Option<PathBuf>,
    /// Allow a non-loopback listen address (needs a token and --root)
    #[arg(long, requires = "listen")]
    pub allow_remote: bool,
    /// Tenants file: named callers, each with its own token (from the
    /// environment), request rate and in-flight cap
    #[arg(long, requires = "listen", conflicts_with = "token_env")]
    pub tenants: Option<PathBuf>,
    /// Analysis threads (default: one per CPU, at most 32)
    #[arg(long, requires = "listen")]
    pub workers: Option<usize>,
    /// Analysis requests that may wait for a worker; beyond that, 503
    #[arg(long, requires = "listen", default_value_t = 64)]
    pub queue: usize,
    /// Connections open at once; beyond that, 503
    #[arg(long, requires = "listen", default_value_t = 256)]
    pub max_connections: usize,
    /// Connections open at once from one client address; beyond that, 503
    #[arg(long, requires = "listen", default_value_t = 64)]
    pub per_ip: usize,
    /// Seconds one analysis request may take, queue wait included; past it
    /// the answer is 504 with an INCONCLUSIVE body (`--listen` only)
    #[arg(long, value_name = "SECONDS", requires = "listen", value_parser = clap::value_parser!(u64).range(1..=86_400))]
    pub analysis_timeout: Option<u64>,
    /// Accept OIDC bearer tokens from this issuer (`iss`); needs --tenants,
    /// --oidc-audience and --oidc-jwks
    #[arg(long, requires_all = ["tenants", "oidc_audience", "oidc_jwks"])]
    pub oidc_issuer: Option<String>,
    /// Audience (`aud`) OIDC tokens must be for
    #[arg(long, requires = "oidc_issuer")]
    pub oidc_audience: Option<String>,
    /// Pinned JWKS file holding the issuer's signing keys (re-read when it changes)
    #[arg(long, requires = "oidc_issuer")]
    pub oidc_jwks: Option<PathBuf>,
    /// Token claim naming the tenant
    #[arg(long, requires = "oidc_issuer", default_value = "codeproof_tenant")]
    pub oidc_tenant_claim: String,
}

fn write_or_print(content: &str, output: Option<&Path>) -> Result<()> {
    match output {
        Some(p) => write_file(p, content),
        None => {
            print!("{}", crate::term::for_stdout(content));
            Ok(())
        }
    }
}

pub fn run_evidence(a: EvidenceArgs) -> Result<ExitCode> {
    let report = load_any_report(&a.from)?;
    write_or_print(&format!("{}\n", report.to_json()?), a.output.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

/// Protects the base policy files kept in the repository, and their
/// signatures, as the policy file itself is: a change could otherwise put
/// another signed layer in the place of one (1.0.0-rc.3 audit).
fn protect_layer_files(policy: &mut Policy, repo: &Path, layers: &[PathBuf]) -> Result<()> {
    for layer in layers {
        if let Some(rel) = gate::policy_repo_path(repo, layer)? {
            let pattern = globset::escape(&rel);
            policy.protect.paths.push(format!("{pattern}.att.json"));
            policy.protect.paths.push(pattern);
        }
    }
    Ok(())
}

/// Refuses an approver key that is also the gate's signing key: the gate
/// would be approving its own protected changes.
fn refuse_self_approval(approver: Option<&Path>, sign: Option<&Path>) -> Result<()> {
    let (Some(a), Some(s)) = (approver, sign) else {
        return Ok(());
    };
    let signer = codeproof::signer::SignerRef::parse(s)?.public_key_pem()?;
    if codeproof::artifact::compute_public_key_id(&signer) == keys::key_id(a)? {
        anyhow::bail!(
            "--approver-key and --sign-key are the same key: the gate must not approve its own protected changes"
        );
    }
    Ok(())
}

/// Refuses a configured key that the revocation list names.
fn refuse_revoked(revoked: &keys::RevocationList, what: &str, key: Option<&Path>) -> Result<()> {
    if let Some(k) = key {
        let id = keys::key_id(k)?;
        if revoked.is_revoked(&id) {
            anyhow::bail!("{what} {} (key id {id}) is revoked", k.display());
        }
    }
    Ok(())
}

pub fn run_gate(mut a: GateArgs) -> Result<ExitCode> {
    if let (Some(log), Some(out)) = (&a.log, &a.decision_out) {
        translog::refuse_as_output(log, out)?;
    }
    // Those given as options were compared before the command was run.
    let not_out = |what: &str, input: &Path| match &a.decision_out {
        Some(out) => codeproof::output::refuse_input("--decision-out", out, what, input),
        None => Ok(()),
    };
    for layer in &a.base_policies {
        not_out("the attestation of a --base-policy", &default_att(layer))?;
    }
    let repo_top = gate::repo_toplevel(&a.repo).unwrap_or_else(|_| a.repo.clone());
    let (changed_paths, changed_submodules) = match (&a.diff, &a.changed_files) {
        (Some(base), _) => (
            Some(changed_paths_since(&a.repo, base)?),
            gate::changed_submodules_since(&a.repo, base)?,
        ),
        (None, Some(f)) => {
            let list = fs::read(f).with_context(|| format!("Failed to read {}", f.display()))?;
            let listed = gate::changed_files(&repo_top, &list)?;
            (Some(listed.paths), listed.trees)
        }
        (None, None) => (None, Vec::new()),
    };
    // Before any of them is used: the change must not have put its own keys
    // and lists in place of those it is judged with.
    let trust = TrustFiles::new(Some(&repo_top), changed_paths.as_deref(), a.diff.as_deref())?;
    a.revoked = trust.given("--revoked", a.revoked.as_deref())?;
    a.evidence_key = trust.given("--evidence-key", a.evidence_key.as_deref())?;
    a.approver_key = trust.given("--approver-key", a.approver_key.as_deref())?;
    a.layer_key = trust.given("--layer-key", a.layer_key.as_deref())?;
    a.log_key = trust.given("--log-key", a.log_key.as_deref())?;
    a.log_checkpoint = trust.given("--log-checkpoint", a.log_checkpoint.as_deref())?;
    for (n, k) in &mut a.layer_keys {
        *k = trust.file(&format!("--layer-key-for {n}"), k)?;
    }
    if let Some(log) = &a.log {
        trust.check_log(log)?;
    }
    let revoked = match &a.revoked {
        Some(p) => keys::RevocationList::load(p)?,
        None => keys::RevocationList::default(),
    };
    let mut configured: Vec<(String, &Path)> = [
        ("--evidence-key", a.evidence_key.as_deref()),
        ("--approver-key", a.approver_key.as_deref()),
        ("--layer-key", a.layer_key.as_deref()),
        ("--sign-key", a.sign_key.as_deref()),
    ]
    .into_iter()
    .filter_map(|(w, k)| k.map(|k| (w.to_string(), k)))
    .collect();
    for (n, k) in &a.layer_keys {
        configured.push((format!("--layer-key-for {n}"), k.as_path()));
    }
    for (what, k) in &configured {
        refuse_revoked(&revoked, what, Some(k))?;
    }
    // Not one of `configured`: what the log says of the key that signs its
    // own checkpoints is worth as much as that key (as for `verify-log`).
    refuse_revoked(&revoked, "--log-key", a.log_key.as_deref())?;
    // The log is the trust anchor for revocation and rollback: read it
    // before anything is decided, and refuse a log that does not verify.
    let mut logged_serial = Default::default();
    // How many entries that were, and the hash of the last one.
    let mut seen: Option<(usize, String)> = None;
    // Floors come only from decisions this gate's own key signed, so a
    // record anyone could append cannot raise them. Without a signing key,
    // every logged decision counts.
    let own_key = match (&a.log, &a.sign_key) {
        (Some(_), Some(k)) => {
            let pem = codeproof::signer::SignerRef::parse(k)?.public_key_pem()?;
            let mut f = tempfile::NamedTempFile::new()?;
            std::io::Write::write_all(&mut f, &pem)?;
            Some(f)
        }
        _ => None,
    };
    let mut key_ids = Vec::new();
    if a.log.is_some() {
        for (what, k) in &configured {
            key_ids.push((what, *k, keys::key_id(k)?));
        }
    }
    // The floors in these entries, if they revoke no key of this run.
    let floors = |log: &Path, entries: &[translog::Entry]| -> Result<_> {
        let in_log = translog::revocations(entries);
        for (what, k, id) in &key_ids {
            if let Some(at) = in_log.get(id) {
                anyhow::bail!(
                    "{what} {} (key id {id}) was revoked at entry {at} of {}",
                    k.display(),
                    log.display()
                );
            }
        }
        Ok(translog::layer_serials(entries, |record| match &own_key {
            None => true,
            Some(f) => codeproof::schemas::read_signed::<Decision>("decision", record.as_bytes())
                .ok()
                .and_then(|d| d.verify(Some(f.path())).ok())
                .unwrap_or(false),
        }))
    };
    if let Some(log) = &a.log
        && log.exists()
    {
        let entries = translog::read(log)?;
        if let Err(why) = translog::verify_entries(&entries) {
            anyhow::bail!("{} does not verify: {why}", log.display());
        }
        logged_serial = floors(log, &entries)?;
        seen = entries.last().map(|e| (entries.len(), e.hash.clone()));
    }
    // After that: a log exchanged since is found when the decision is logged.
    if let (Some(log), Some(cp), Some(key)) = (&a.log, &a.log_checkpoint, &a.log_key) {
        let v = translog::verify(log, Some((&load_checkpoint(cp)?, key.as_path())))?;
        if !v.valid {
            anyhow::bail!(
                "{} does not hold checkpoint {}: {}",
                log.display(),
                cp.display(),
                v.reason.unwrap_or_default()
            );
        }
    }
    let mut min_serial: std::collections::BTreeMap<String, u64> = Default::default();
    for (n, v) in &a.min_layer_versions {
        let m = min_serial.entry(n.clone()).or_insert(*v);
        *m = (*m).max(*v);
    }
    let keyring = match &a.keyring {
        Some(p) => Some(keys::Keyring::load_from(p, &|what, f| {
            not_out(what, f)?;
            trust.file(what, f)
        })?),
        None => None,
    };
    if let Some(ring) = &keyring {
        for (role, k) in [
            ("evidence", a.evidence_key.as_deref()),
            ("approval", a.approver_key.as_deref()),
            ("decision", a.sign_key.as_deref()),
            ("log", a.log_key.as_deref()),
        ] {
            if let Some(k) = k {
                ring.check_file(k, role)?;
            }
        }
    }
    refuse_self_approval(a.approver_key.as_deref(), a.sign_key.as_deref())?;
    let mut policy = Policy::load(&a.policy)?;
    // Only of this repository's own layer: an organisation protects paths
    // that some repositories do not have.
    let unused = changed_paths.as_deref().and_then(|changed| {
        gate::protects_nothing_note(&policy.policy.protect, &repo_top, changed)
    });
    let mut layer_refs = Vec::new();
    // A layer the log's decisions used and this run was not given: its
    // floor cannot be checked, since a layer is known by its name.
    let logged_layers: std::collections::BTreeSet<String> =
        logged_serial.keys().map(|(n, _)| n.clone()).collect();
    let missing_layers: Vec<String>;
    if !a.base_policies.is_empty() {
        if a.layer_key.is_none() && a.layer_keys.is_empty() {
            anyhow::bail!("--base-policy needs --layer-key or --layer-key-for NAME=PATH");
        }
        let (merged, refs) = policy_layers::resolve_with(
            &a.base_policies,
            &policy_layers::LayerTrust {
                default_key: a.layer_key.as_deref(),
                named: &a.layer_keys,
                keyring: keyring.as_ref(),
                min_serial,
                logged_serial,
                strict: a.strict,
            },
            &policy.policy,
        )?;
        policy.policy = merged;
        layer_refs = refs;
        missing_layers = logged_layers
            .into_iter()
            .filter(|n| !layer_refs.iter().any(|l| l.name == *n))
            .collect();
        protect_layer_files(&mut policy.policy, &repo_top, &a.base_policies)?;
    } else if !a.layer_keys.is_empty() || !a.min_layer_versions.is_empty() {
        anyhow::bail!("--layer-key-for and --min-layer-version apply to --base-policy layers");
    } else {
        missing_layers = logged_layers.into_iter().collect();
    }
    let mut reports = Vec::with_capacity(a.reports.len());
    let mut evidence = Vec::with_capacity(a.reports.len());
    let mut unbound = Vec::with_capacity(a.reports.len());
    for r in &a.reports {
        let (mut report, mut integrity) = load_report_checked(r, a.evidence_key.as_deref())?;
        // Evidence about this repository must be about its HEAD.
        unbound.push(gate::bind_evidence(
            r,
            &mut report,
            &mut integrity,
            Some(&a.repo),
        )?);
        reports.push(report);
        evidence.push(integrity);
    }
    let partial = gate::note_directories(&a.repo, &reports, &mut evidence);
    let changed_paths_base = match &a.diff {
        Some(base) => Some(codeproof::git::resolve_commit(&a.repo, base)?),
        None => None,
    };
    let (changed_paths_head, changed_paths_parents) = match &changed_paths {
        Some(_) => gate::judged_commit(&a.repo)?,
        None => (None, vec![]),
    };
    // A branch name as the base is where a test of the change could have moved
    // it to, in this clone (1.0.0-rc.9 audit).
    let no_commits = a.diff.as_ref().filter(|base| {
        !matches!(base.as_str(), "HEAD" | "@")
            && changed_paths_head.is_some()
            && changed_paths_base == changed_paths_head
            && changed_paths.as_ref().is_some_and(Vec::is_empty)
    });
    let no_commits = no_commits.map(|base| {
        format!(
            "--diff {base} is the commit that is checked out, and nothing is uncommitted: no change was looked at. For a change of several commits give the id of the commit it starts from, as the platform names it"
        )
    });
    let approval = match &a.approval {
        Some(p) => Some(api::read_approval(p)?),
        None => None,
    };
    let levels = codeproof::accept::policy::confidence_levels(&policy.policy, &reports);
    let mut decision = gate::decide(
        &policy,
        &reports,
        &GateOptions {
            expected_policy_digest: a.policy_digest.clone(),
            changed_paths,
            changed_submodules,
            policy_repo_path: gate::policy_repo_path(&repo_top, &a.policy)?,
            changed_paths_from: a.diff.as_ref().map(|b| format!("diff:{b}")),
            changed_paths_base,
            checkout_base: None,
            changed_paths_head,
            changed_paths_parents,
            approval,
            approver_key: a.approver_key.clone(),
            repo_root: Some(repo_top.clone()),
            evidence,
            unbound,
            strict: a.strict,
        },
    )?;
    decision.warnings.extend(trust.notes());
    decision.warnings.extend(unused);
    decision.warnings.extend(partial);
    decision.warnings.extend(no_commits);
    for name in &missing_layers {
        decision.warnings.push(format!(
            "policy layer `{name}` was used by earlier decisions in the log and is not among the layers of this one (--min-layer-version {name}=SERIAL requires it)"
        ));
    }
    if !layer_refs.is_empty() {
        decision.policy.layers = layer_refs;
    }
    // From here on, a gate that does not write its decision, or not log it,
    // leaves none: the older one is gone before anything can take long (a
    // signer, the log), also if this gate is killed.
    let removed = std::cell::Cell::new(false);
    if let Some(p) = &a.decision_out {
        let emptied = match &a.log {
            Some(log) => translog::refuse_as_output(log, p)
                .and_then(|()| codeproof::output::empty_older(p))
                .context("the decision was not logged"),
            None => codeproof::output::empty_older(p),
        };
        removed.set(emptied?);
    }
    let say_removed = |e: anyhow::Error| {
        match &a.decision_out {
        Some(p) if removed.get() => e.context(format!(
            "an older decision at {} was removed, and none is written (an empty file there is no decision)",
            p.display()
        )),
        _ => e,
    }
    };
    // The digest covers the warnings too.
    decision.seal().map_err(say_removed)?;
    if let Some(key) = &a.sign_key {
        decision.sign(key).map_err(say_removed)?;
    }
    let json = serde_json::to_string_pretty(&decision)?;
    let written = format!("{json}\n");
    // Where the decision is, once it is logged.
    let mut logged = None;
    if let Some(log) = &a.log {
        // Nobody finds a decision there that is not in the log, not even if
        // this gate is killed. And a full disk is found before the decision
        // is logged. A pipe is opened before the log is taken and written
        // after it is given back: its reader may take long, and other gates
        // wait for the log.
        let prepare = |p: &Path| {
            codeproof::output::prepare(p, written.clone().into_bytes())
                .context("the decision was not logged")
        };
        let is_stream = |p: &&PathBuf| codeproof::output::is_stream(p);
        let stream = a.decision_out.as_ref().filter(is_stream);
        let file = a.decision_out.as_ref().filter(|_| stream.is_none());
        let stream = stream.map(|p| prepare(p)).transpose()?;
        let allowed = |entries: &[translog::Entry]| {
            // Another gate may have logged a newer layer, or a revocation,
            // since this one read the log.
            let known = seen.as_ref().map_or(0, |(n, _)| *n);
            if let Some((n, hash)) = &seen
                && entries.get(n - 1).is_none_or(|e| e.hash != *hash)
            {
                anyhow::bail!(
                    "{} was cut or exchanged while the gate ran: it no longer holds what the gate had read",
                    log.display()
                );
            }
            policy_layers::refuse_older(&decision.policy.layers, &floors(log, &entries[known..])?)
        };
        // Everything else about the place happens while the log is this
        // gate's: of two gates with one --decision-out, the file has the
        // decision that was logged last.
        let place = |p: &Path| {
            // What it leads to may be another file by now, or hold the
            // decision of a gate that was faster.
            let newer = translog::refuse_as_output(log, p)
                .and_then(|()| codeproof::output::empty_older(p))
                .context("the decision was not logged")?;
            removed.set(removed.get() || newer);
            prepare(p)
        };
        let ready = |entries: &[translog::Entry]| {
            let allowed = allowed(entries);
            let hold =
                codeproof::interrupt::hold().context("interrupted: the decision was not logged")?;
            // A refused gate leaves no decision, an older one neither.
            let file = file.map(|p| place(p)).transpose();
            allowed.and(file).map(|file| (file, hold))
        };
        let (e, put) = translog::append_then(
            &translog::Disk::REAL,
            log,
            "decision",
            json.as_bytes(),
            ready,
            |_, (file, _hold)| file.map_or(Ok(()), |file| file.put()),
        )
        .map_err(say_removed)?;
        let entry = format!(
            "entry {} of {} ({})",
            e.seq,
            codeproof::term::sanitize(&log.display().to_string()),
            e.hash
        );
        // It is in the log, whether or not anybody can be told.
        eprintln!("logged decision as {entry}");
        let put = put.and_then(|()| stream.map_or(Ok(()), |to| to.put()));
        put.with_context(|| format!("the decision is logged as {entry}, but only there"))?;
        logged = Some(entry);
    } else if let Some(p) = &a.decision_out {
        // Entirely or not at all, also behind a link.
        codeproof::output::prepare(p, written.into_bytes())
            .and_then(|file| file.put())
            .map_err(say_removed)?;
    }
    match a.format {
        GateFormat::Terminal => {
            print!("{}", crate::term::paint(&render_decision(&decision)));
            // At which level is in the evidence, and it decides how much a
            // bound that holds is worth.
            if let Some(line) = levels.line() {
                say!("  {line}");
            }
        }
        GateFormat::Json => println!("{}", crate::term::json_visible(&json)),
    }
    if let (Some(entry), Some(e)) = (&logged, codeproof::term::stdout_error()) {
        anyhow::bail!(
            "the decision is logged as {entry}, but cannot be written to standard output: {e}"
        );
    }
    Ok(ExitCode::from(decision.outcome.exit_code()))
}

pub fn run_approve(mut a: ApproveArgs) -> Result<ExitCode> {
    // Here only: an approval that was given goes on to count.
    if let Some(why) = codeproof::accept::evidence::unreadable_name(&a.approved_by) {
        anyhow::bail!(
            "--approved-by {:?} {why}: name who approves the change",
            a.approved_by
        );
    }
    let changed = changed_paths_since(&a.repo, &a.diff)?;
    let root = gate::repo_toplevel(&a.repo)?;
    let trust = TrustFiles::new(Some(&root), Some(&changed), Some(&a.diff))?;
    a.layer_key = trust.given("--layer-key", a.layer_key.as_deref())?;
    for (n, k) in &mut a.layer_keys {
        *k = trust.file(&format!("--layer-key-for {n}"), k)?;
    }
    let mut policy = Policy::load(&a.policy)?;
    // The gate protects what the organisation's layers protect too, and an
    // approval must cover exactly the same paths.
    if !a.base_policies.is_empty() {
        if a.layer_key.is_none() && a.layer_keys.is_empty() {
            anyhow::bail!("--base-policy needs --layer-key or --layer-key-for NAME=PATH");
        }
        policy.policy = policy_layers::resolve_with(
            &a.base_policies,
            &policy_layers::LayerTrust {
                default_key: a.layer_key.as_deref(),
                named: &a.layer_keys,
                ..Default::default()
            },
            &policy.policy,
        )?
        .0;
    } else if a.layer_key.is_some() || !a.layer_keys.is_empty() {
        anyhow::bail!("--layer-key and --layer-key-for apply to --base-policy layers");
    }
    protect_layer_files(&mut policy.policy, &root, &a.base_policies)?;
    let base = codeproof::git::resolve_commit(&a.repo, &a.diff)?;
    let found = gate::ProtectedChanges::find(
        &policy.policy.protect.paths,
        gate::policy_repo_path(&root, &a.policy)?.as_deref(),
        Some(&root),
        &changed,
        &gate::changed_submodules_since(&a.repo, &a.diff)?,
        Some(&base),
    )?;
    let hits = &found.paths;
    if hits.is_empty() {
        anyhow::bail!("the change does not modify any protected path; nothing to approve");
    }
    if a.valid_for == 0 {
        anyhow::bail!("--valid-for must be at least 1 hour");
    }
    let cd = found.digest(&root)?;
    let expires_at = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_hours(i64::from(a.valid_for)))
        .context("--valid-for is out of range")?;
    let msg = Approval::message_v2(&policy.digest, &cd, &a.approved_by, &expires_at);
    let (key_id, sig) = codeproof::artifact::sign_message_ed25519(msg.as_bytes(), &a.sign_key)?;
    let approval = Approval {
        version: gate::APPROVAL_VERSION,
        policy_digest: policy.digest.clone(),
        changes_digest: cd,
        approved_by: a.approved_by,
        expires_at: Some(expires_at),
        key_id,
        signature_hex: sig,
    };
    write_or_print(
        &format!("{}\n", serde_json::to_string_pretty(&approval)?),
        Some(&a.output),
    )?;
    note!(
        "Approved {} protected change(s) until {expires_at}: {}",
        hits.len(),
        hits.join(", ")
    );
    // What the approver would not find in the diff of those files.
    for note in found.approval_notes(&root) {
        note!("note: {note}");
    }
    Ok(ExitCode::SUCCESS)
}

pub fn run_seal(a: SealArgs) -> Result<ExitCode> {
    let raw = fs::read_to_string(&a.report)
        .with_context(|| format!("Failed to read {}", a.report.display()))?;
    let mut report: codeproof::accept::evidence::AcceptanceReport = serde_json::from_str(&raw)
        .with_context(|| {
            format!(
                "{} is not an acceptance report (verification reports are sealed by `verify` and signed with `verify --sign-key`)",
                a.report.display()
            )
        })?;
    // A seal that does not match says that the report was changed since. A
    // new one would hide that.
    if let Some(seal) = &report.seal {
        if report.content_digest()? != seal.digest {
            anyhow::bail!(
                "{} was modified after it was sealed: make the report again, or, if the change is meant, remove its `seal` first",
                a.report.display()
            );
        }
        if let Some(why) = codeproof::schemas::unsigned_part("acceptance-report", &raw)? {
            anyhow::bail!("{}: {why}", a.report.display());
        }
    }
    // Never seal what reading the report would refuse to believe: a forged
    // proof claim or a bare statistical pass is held to its evidence kind first.
    codeproof::accept::evidence::enforce_evidence_kinds(&mut report);
    report.seal(a.sign_key.as_deref())?;
    let out = a.output.as_ref().unwrap_or(&a.report);
    write_or_print(&format!("{}\n", report.to_json()?), Some(out))?;
    let seal = report.seal.as_ref().expect("sealed above");
    note!(
        "Sealed {} ({}){}",
        out.display(),
        seal.digest,
        seal.signature
            .as_ref()
            .map(|s| format!(", signed by key {}", s.key_id))
            .unwrap_or_default()
    );
    Ok(ExitCode::SUCCESS)
}

pub fn run_check_decision(a: CheckDecisionArgs) -> Result<ExitCode> {
    let raw = fs::read_to_string(&a.decision)
        .with_context(|| format!("Failed to read {}", a.decision.display()))?;
    let d: Decision = codeproof::schemas::read_signed("decision", raw.as_bytes())
        .with_context(|| format!("{} is not a decision record", a.decision.display()))?;
    let intact = d.verify(a.verify_key.as_deref())?;
    let mut ok = intact;
    // Every key the record relies on, with the role it acted in.
    let mut used: Vec<(String, String, String)> = Vec::new();
    if let Some(sig) = &d.signature {
        used.push((
            "decision signature".into(),
            "decision".into(),
            sig.key_id.clone(),
        ));
    }
    for l in &d.policy.layers {
        used.push((
            format!("policy layer {}", l.name),
            format!("layer:{}", l.name),
            l.key_id.clone(),
        ));
    }
    if let Some(k) = &d.protection.approver_key_id {
        used.push(("approval".into(), "approval".into(), k.clone()));
    }
    for e in &d.evidence {
        if let Some(k) = &e.key_id {
            used.push((format!("evidence {}", e.path), "evidence".into(), k.clone()));
        }
    }
    // A key that evidence only names has not signed it: whether that key may
    // be trusted then says nothing (1.0.0-rc.6 audit).
    if a.keyring.is_some() || a.revoked.is_some() || a.log.is_some() {
        for e in &d.evidence {
            if let Some(k) = e.claimed_key() {
                say!(
                    "Decision record relies on evidence {} that names key {k}, but its signature did not verify when the decision was made",
                    e.path
                );
                ok = false;
            }
        }
    }
    if let Some(p) = &a.keyring {
        let ring = keys::Keyring::load(p)?;
        // The keyring vouches for keys, so the signature must verify
        // against the keyring's copy of the key it claims.
        match &d.signature {
            None => {
                say!("Decision record is not signed, and --keyring requires a signature");
                ok = false;
            }
            Some(sig) => {
                // A key outside the keyring is reported with the others below.
                if let Ok(entry) = ring.check(&sig.key_id, "decision", d.decided_at)
                    && !d.verify(Some(entry.public_key.as_path()))?
                {
                    say!(
                        "Decision record's signature does not verify against keyring key {}",
                        sig.key_id
                    );
                    ok = false;
                }
            }
        }
        for (what, role, id) in &used {
            if let Err(why) = ring.check(id, role, d.decided_at) {
                say!("Decision record's {what}: {why:#}");
                ok = false;
            }
        }
    }
    if let Some(log) = &a.log {
        let entries = translog::read(log)?;
        match translog::verify_entries(&entries) {
            Err(why) => {
                say!("{} does not verify: {why}", log.display());
                ok = false;
            }
            Ok(_) => {
                // The logged record must itself be an intact decision with
                // this digest, not a stub that only names it.
                let logged = entries.iter().find(|e| {
                    e.kind == "decision"
                        && codeproof::schemas::read_signed::<Decision>(
                            "decision",
                            e.record.as_bytes(),
                        )
                        .ok()
                        .filter(|l| l.decision_digest == d.decision_digest)
                        .and_then(|l| l.verify(None).ok())
                        .unwrap_or(false)
                });
                match logged {
                    None => {
                        say!("Decision record is not in {}", log.display());
                        ok = false;
                    }
                    Some(e) => {
                        let revoked = translog::revocations(&entries);
                        for (what, _, id) in &used {
                            if let Some(&at) = revoked.get(&id.to_ascii_lowercase())
                                && at < e.seq
                            {
                                say!(
                                    "Decision record relies on key {id} ({what}), revoked at entry {at}, before it was logged at entry {}",
                                    e.seq
                                );
                                ok = false;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(p) = &a.revoked {
        let revoked = keys::RevocationList::load(p)?;
        let mut named: Vec<(String, &str)> = Vec::new();
        if let Some(sig) = &d.signature {
            named.push(("decision signature".into(), sig.key_id.as_str()));
        }
        for l in &d.policy.layers {
            named.push((format!("policy layer {}", l.name), l.key_id.as_str()));
        }
        if let Some(k) = &d.protection.approver_key_id {
            named.push(("approval".into(), k.as_str()));
        }
        for e in &d.evidence {
            if let Some(k) = &e.key_id {
                named.push((format!("evidence {}", e.path), k.as_str()));
            }
        }
        for (what, id) in named {
            if revoked.is_revoked(id) {
                say!("Decision record relies on revoked key {id} ({what})");
                ok = false;
            }
        }
    }
    if ok {
        say!(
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
        say!(
            "Decision record does NOT verify: {}",
            match &a.verify_key {
                _ if intact =>
                    "the record itself is intact, but something it relies on is not in order (named above)",
                Some(_) => "it was altered or not signed by the given key",
                None => "it was altered",
            }
        );
        Ok(ExitCode::from(2))
    }
}

pub fn run_export(t: ExportTarget) -> Result<ExitCode> {
    let ExportTarget::Intelos(a) = t;
    let mut opts = ExportOptions {
        subject: a.subject,
        task: a.task,
        repo: a.repo,
        bind_files: a.bind,
        detail: intelos::DetailVersion::parse(&a.detail)?,
        integrity: None,
    };
    let env = match (&a.from, &a.decision) {
        (Some(from), _) => {
            let (report, integrity) =
                codeproof::accept::evidence::load_report_checked(from, a.evidence_key.as_deref())?;
            opts.integrity = Some(integrity.integrity);
            intelos::from_acceptance_report(&report, &opts)?
        }
        (None, Some(path)) => {
            let raw = fs::read_to_string(path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let d: Decision = codeproof::schemas::read_signed("decision", raw.as_bytes())
                .with_context(|| format!("{} is not a decision record", path.display()))?;
            intelos::from_decision(&d, a.verify_key.as_deref(), &opts)?
        }
        (None, None) => unreachable!("clap requires --from or --decision"),
    };
    write_or_print(&format!("{}\n", env.to_json()?), a.output.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

pub fn run_api(a: ApiArgs) -> Result<ExitCode> {
    if let Some(addr) = &a.listen {
        let token = match &a.token_env {
            Some(var) => {
                let t = std::env::var(var)
                    .with_context(|| format!("environment variable {var} (token) is not set"))?;
                if t.len() < 16 {
                    anyhow::bail!("the token in {var} is shorter than 16 characters");
                }
                Some(t)
            }
            None => None,
        };
        let cfg = codeproof::api_http::HttpConfig {
            api: ApiConfig {
                allow_exec: a.allow_exec,
            },
            token,
            root: a.root.clone(),
            allow_remote: a.allow_remote,
            tenants: match &a.tenants {
                Some(p) => codeproof::api_http::load_tenants(p)?,
                None => vec![],
            },
            limits: codeproof::api_http::Limits {
                workers: a
                    .workers
                    .unwrap_or_else(|| codeproof::api_http::Limits::default().workers),
                queue: a.queue,
                max_connections: a.max_connections,
                per_ip: a.per_ip,
            },
            analysis_timeout: a.analysis_timeout.map(std::time::Duration::from_secs),
            oidc: match (&a.oidc_issuer, &a.oidc_audience, &a.oidc_jwks) {
                (Some(issuer), Some(audience), Some(jwks)) => Some(std::sync::Arc::new(
                    codeproof::oidc::Validator::new(codeproof::oidc::OidcConfig {
                        issuer: issuer.clone(),
                        audience: audience.clone(),
                        jwks: jwks.clone(),
                        tenant_claim: a.oidc_tenant_claim.clone(),
                    })?,
                )),
                _ => None,
            },
        };
        if cfg.oidc.is_none()
            && let Some(t) = cfg.tenants.iter().find(|t| t.token.is_empty())
        {
            anyhow::bail!(
                "tenant {} has no token_env; tenants without a static token need --oidc-issuer",
                t.name
            );
        }
        let listener = codeproof::api_http::bind(addr, &cfg)?;
        note!(
            "codeproof api listening on http://{}{}",
            listener.local_addr()?,
            if !cfg.tenants.is_empty() {
                " (tenants)"
            } else if cfg.token.is_none() {
                " (no token: loopback clients only)"
            } else {
                ""
            }
        );
        codeproof::api_http::serve(listener, &cfg, None)?;
        return Ok(ExitCode::SUCCESS);
    }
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

use codeproof::accept::eval::{adversarial, agent, dataset, judge, model, serving};
use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict};

#[derive(Debug, clap::Subcommand)]
pub enum EvalCommand {
    /// Score a model's predictions on a dataset (statistical evidence, Wilson interval)
    Model(Box<EvalModelArgs>),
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
    /// Perturb failing and near-miss items into candidates for human review
    Perturb(EvalPerturbArgs),
    /// Add reviewed, signed candidates to a golden dataset
    Promote(EvalPromoteArgs),
}

#[derive(Debug, Args)]
pub struct EvalPerturbArgs {
    /// Dataset JSONL (`id`, `input`, `expected`)
    #[arg(long)]
    pub dataset: PathBuf,
    /// Predictions JSONL (`id`, `output`, optional `error` and `confidence`)
    #[arg(long)]
    pub predictions: PathBuf,
    #[arg(long, value_enum, default_value = "exact")]
    pub scorer: model::Scorer,
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Tolerance), allow_negative_numbers = true)]
    pub tolerance: f64,
    /// Correct predictions with a `confidence` below this are near misses
    #[arg(long, default_value_t = 0.6, value_parser = limit(Limit::Stated), allow_negative_numbers = true)]
    pub near_miss_confidence: f64,
    /// Perturbation to apply; repeatable (default: all of case, whitespace,
    /// punctuation, typo, distractor, injection)
    #[arg(long = "perturbation")]
    pub perturbations: Vec<String>,
    /// Write the candidates (JSONL, every one `pending_review`) here
    #[arg(long, short)]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub struct EvalPromoteArgs {
    /// The reviewed candidate file (each `status` set to approved or rejected)
    #[arg(long)]
    pub reviewed: PathBuf,
    /// A `golden-additions` attestation over the reviewed file
    #[arg(long)]
    pub attestation: PathBuf,
    /// The reviewer's public key
    #[arg(long)]
    pub reviewer_key: PathBuf,
    /// The golden dataset JSONL to append to
    #[arg(long)]
    pub golden: PathBuf,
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
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Tolerance), allow_negative_numbers = true)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Confidence), allow_negative_numbers = true)]
    pub confidence: f64,
    #[arg(long, requires = "min_samples", value_parser = limit(Limit::Share), allow_negative_numbers = true)]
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
    #[arg(long, default_value_t = 0.5, value_parser = limit(Limit::Share), allow_negative_numbers = true)]
    pub p: f64,
    /// Largest acceptable half-width of the interval
    #[arg(long, value_parser = limit(Limit::HalfWidth), allow_negative_numbers = true)]
    pub margin: f64,
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Confidence), allow_negative_numbers = true)]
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
    /// Attestation over the human label file (`codeproof attest sign --purpose human-labels`)
    #[arg(long, requires = "reviewer_key")]
    pub human_attestation: Option<PathBuf>,
    /// Public key the human-label attestation must verify against
    #[arg(long, requires = "human_attestation")]
    pub reviewer_key: Option<PathBuf>,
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
    #[arg(long, value_parser = limit(Limit::Agreement), allow_negative_numbers = true)]
    pub min_agreement: Option<f64>,
    /// Fewest calibration items that can support a PASS
    #[arg(long, default_value_t = 30)]
    pub min_calibration_n: usize,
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
    #[arg(long, required_unless_present_any = ["runner", "endpoint"])]
    pub predictions: Option<PathBuf>,
    /// Command that writes predictions: run with `sh -c`, with CODEPROOF_DATASET
    /// and CODEPROOF_PREDICTIONS set
    #[arg(long, conflicts_with = "predictions")]
    pub runner: Option<String>,
    #[command(flatten)]
    pub endpoint: EndpointArgs,
    #[arg(long, value_enum, default_value = "exact")]
    pub scorer: model::Scorer,
    /// Absolute tolerance for the numeric scorer
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Tolerance), allow_negative_numbers = true)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Confidence), allow_negative_numbers = true)]
    pub confidence: f64,
    /// Pass only when the interval's lower bound is at least this score
    #[arg(long, requires = "min_samples", value_parser = limit(Limit::Share), allow_negative_numbers = true)]
    pub min_score: Option<f64>,
    /// ...and at least this many items were scored
    #[arg(long, requires = "min_score")]
    pub min_samples: Option<usize>,
    /// Also evaluate each value of this item attribute separately, with a
    /// worst-slice gate (repeatable)
    #[arg(long = "slice-by")]
    pub slice_by: Vec<String>,
    /// A slice with fewer items makes the worst-slice gate inconclusive
    #[arg(long, default_value_t = 30)]
    pub min_slice_n: usize,
    /// Write the acceptance report here instead of stdout
    #[arg(long)]
    pub output: Option<PathBuf>,
}

/// Built-in adapter for OpenAI-compatible servers (vLLM, Ollama, llama.cpp, TGI, …).
#[derive(Debug, Args)]
pub struct EndpointArgs {
    /// Base URL of an OpenAI-compatible API, e.g. http://127.0.0.1:8000/v1
    /// (http only for loopback hosts)
    #[arg(long, conflicts_with_all = ["predictions", "runner"], requires = "endpoint_model")]
    pub endpoint: Option<String>,
    /// Model name to request from the endpoint
    #[arg(long, requires = "endpoint")]
    pub endpoint_model: Option<String>,
    /// Environment variable that holds the API key (never passed on the command line)
    #[arg(long, requires = "endpoint")]
    pub api_key_env: Option<String>,
    /// System prompt sent before each item
    #[arg(long, requires = "endpoint")]
    pub system: Option<String>,
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Amount), allow_negative_numbers = true)]
    pub temperature: f64,
    #[arg(long)]
    pub max_tokens: Option<u64>,
    /// Sampling seed sent with every request
    #[arg(long = "sampling-seed")]
    pub sampling_seed: Option<u64>,
    /// Per-request timeout in seconds
    #[arg(long, default_value_t = 120)]
    pub request_timeout: u64,
    /// Price per million input tokens, to fill cost_usd
    #[arg(long, requires = "usd_per_mtok_out", value_parser = limit(Limit::Amount), allow_negative_numbers = true)]
    pub usd_per_mtok_in: Option<f64>,
    /// Price per million output tokens
    #[arg(long, requires = "usd_per_mtok_in", value_parser = limit(Limit::Amount), allow_negative_numbers = true)]
    pub usd_per_mtok_out: Option<f64>,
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
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Tolerance), allow_negative_numbers = true)]
    pub tolerance: f64,
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Confidence), allow_negative_numbers = true)]
    pub confidence: f64,
    /// Largest tolerated drop in score, e.g. 0.02
    #[arg(long, value_parser = limit(Limit::Drop), allow_negative_numbers = true)]
    pub max_regression: Option<f64>,
    /// Fewest paired items that can support PASS or FAIL
    #[arg(long, default_value_t = 30)]
    pub min_samples: usize,
    /// Below this many discordant pairs, use the wider interval that does not
    /// estimate how often the models differ (0: never)
    #[arg(long, default_value_t = 0)]
    pub min_discordant: usize,
    /// No effect since 1.0.0-rc.11: the interval is computed, not resampled
    #[arg(long)]
    pub seed: Option<u64>,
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
    /// Largest acceptable share of overlapping items, from 0 to 1
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Share), allow_negative_numbers = true)]
    pub max_overlap: f64,
    /// Embeddings of the dataset items (JSONL: id, vector, model?, text_sha256?)
    #[arg(long, requires = "corpus_embeddings")]
    pub embeddings: Option<PathBuf>,
    /// Embeddings of a declared corpus, from the same model; repeatable
    #[arg(long = "corpus-embeddings", requires = "embeddings")]
    pub corpus_embeddings: Vec<PathBuf>,
    /// Cosine similarity at or above which an item counts as contaminated
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Cosine), allow_negative_numbers = true)]
    pub similarity: f64,
    /// Largest acceptable share of semantically contaminated items, from 0 to 1
    #[arg(long, default_value_t = 0.0, value_parser = limit(Limit::Share), allow_negative_numbers = true)]
    pub max_semantic_overlap: f64,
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

/// Where the predictions of a run go: beside the report, under the model's
/// name, `org/name` in a directory `org`. A name that is a path from the
/// root or upwards stays below that directory all the same.
fn predictions_path(output: Option<&Path>, model: &str) -> Result<PathBuf> {
    let name: PathBuf = Path::new(model)
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    let name = if name.as_os_str().is_empty() {
        PathBuf::from("model")
    } else {
        name
    };
    let mut file = name.into_os_string();
    file.push(".predictions.jsonl");
    let beside = output.and_then(Path::parent).unwrap_or(Path::new("."));
    let path = beside.join(file);
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    }
    Ok(path)
}

/// Reads a number of the command line that sets a bar.
fn limit(kind: Limit) -> impl Fn(&str) -> std::result::Result<f64, String> + Clone {
    move |s| kind.parse(s)
}

fn finish(report: &AcceptanceReport, output: Option<&Path>) -> Result<ExitCode> {
    write_report(report, output)?;
    note!("verdict: {}", report.verdict.label());
    Ok(ExitCode::from(match report.verdict {
        CheckVerdict::Pass => 0,
        CheckVerdict::Fail => 1,
        CheckVerdict::Inconclusive | CheckVerdict::Info => 3,
    }))
}

/// Says what only the limitations of the report say: that two files which are
/// compared are the same.
fn warn_of_copies(report: &AcceptanceReport) {
    let same = |l: &&String| l.contains("the same, byte for byte");
    for l in report.limitations.iter().filter(same) {
        note!("warning: {l}");
    }
}

/// Writes the report, and what each of its checks says.
fn write_report(report: &AcceptanceReport, output: Option<&Path>) -> Result<()> {
    write_or_print(&format!("{}\n", report.to_json()?), output)?;
    for c in &report.checks {
        note!(
            "{:<13} {:<40} {}",
            c.verdict.label(),
            c.id,
            c.reasons.first().map(String::as_str).unwrap_or("")
        );
    }
    Ok(())
}

pub fn run_eval(cmd: EvalCommand) -> Result<ExitCode> {
    match cmd {
        EvalCommand::Model(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            a.scorer.check(&ds)?;
            let preds_out = || predictions_path(a.output.as_deref(), &a.id.model);
            let mut endpoint_run = None;
            let by_runner = a.predictions.is_none() && a.runner.is_some();
            let (preds_path, runner_completed) = match (&a.predictions, &a.runner) {
                (None, None) if a.endpoint.endpoint.is_some() => {
                    let e = &a.endpoint;
                    let out = preds_out()?;
                    let run = serving::run_endpoint(
                        &ds,
                        &serving::EndpointOptions {
                            base_url: e.endpoint.clone().unwrap_or_default(),
                            model: e.endpoint_model.clone().unwrap_or_default(),
                            api_key_env: e.api_key_env.clone(),
                            system: e.system.clone(),
                            temperature: e.temperature,
                            max_tokens: e.max_tokens,
                            seed: e.sampling_seed,
                            timeout_secs: e.request_timeout,
                            usd_per_mtok_in: e.usd_per_mtok_in,
                            usd_per_mtok_out: e.usd_per_mtok_out,
                        },
                        &out,
                    )?;
                    note!(
                        "{} request(s) to {}, {} error(s); predictions in {}",
                        run.requests,
                        run.url,
                        run.errors,
                        out.display()
                    );
                    endpoint_run = Some(run);
                    (out, true)
                }
                (Some(p), _) => (p.clone(), true),
                (None, Some(cmd)) => {
                    let out = preds_out()?;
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
            let opts = model::ModelEvalOptions {
                scorer: a.scorer,
                tolerance: a.tolerance,
                confidence: a.confidence,
                threshold,
                runner_completed,
            };
            let mut report = model::evaluate_model(&info, &ds, &preds, &opts);
            if !a.slice_by.is_empty() {
                report.checks.extend(model::slice_checks(
                    &info,
                    &ds,
                    &preds,
                    &opts,
                    &model::SliceOptions {
                        fields: a.slice_by.clone(),
                        min_slice_n: a.min_slice_n,
                    },
                ));
                report.verdict = codeproof::accept::evidence::overall_verdict(&report.checks);
            }
            let report = match endpoint_run {
                Some(run) => serving::annotate(
                    report,
                    &run,
                    a.endpoint.endpoint_model.as_deref().unwrap_or_default(),
                ),
                None if by_runner => serving::annotate_runner(report),
                None => report,
            };
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Compare(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            a.scorer.check(&ds)?;
            if a.seed.is_some() {
                note!(
                    "--seed has no effect: the interval of the difference is computed, not resampled"
                );
            }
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
                    min_samples: a.min_samples,
                    min_discordant: a.min_discordant,
                    ..Default::default()
                },
            );
            warn_of_copies(&report);
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Agent(a) => {
            let contracts = agent::AgentContracts::load(&a.contracts)?;
            let traces = agent::load_traces(&a.traces)?;
            for n in traces.notes.iter().chain(&traces.limits) {
                note!("note: {n}");
            }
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
                    item_embeddings: a.embeddings,
                    corpus_embeddings: a.corpus_embeddings,
                    similarity: a.similarity,
                    max_semantic_overlap: a.max_semantic_overlap,
                },
            )?;
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Trials(a) => {
            let info = model_info(&a.id)?;
            let ds = model::load_dataset(&a.dataset)?;
            a.scorer.check(&ds)?;
            let mut files = std::collections::BTreeSet::new();
            for p in &a.predictions {
                if !files.insert(fs::canonicalize(p).unwrap_or_else(|_| p.clone())) {
                    anyhow::bail!("{} is given twice: one file is one trial", p.display());
                }
            }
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
            if let Some(why) = model::same_predictions(&trials) {
                note!("warning: {why}");
            }
            finish(&report, a.output.as_deref())
        }
        EvalCommand::Perturb(a) => {
            let perturbations = if a.perturbations.is_empty() {
                adversarial::PERTURBATIONS
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            } else {
                a.perturbations
            };
            let g = adversarial::generate(
                &a.dataset,
                &a.predictions,
                &adversarial::GenerateOptions {
                    scorer: a.scorer,
                    tolerance: a.tolerance,
                    near_miss_confidence: a.near_miss_confidence,
                    perturbations,
                },
            )?;
            let mut text = String::new();
            for c in &g.candidates {
                text.push_str(&serde_json::to_string(c)?);
                text.push('\n');
            }
            write_file(&a.output, text)?;
            note!(
                "{} candidate(s) from {} failing and {} near-miss item(s) ({} with nothing to perturb) in {}; all are pending_review",
                g.candidates.len(),
                g.failing,
                g.near_miss,
                g.skipped,
                a.output.display()
            );
            note!(
                "next: set each status to approved or rejected, then `codeproof attest sign --purpose golden-additions` and `codeproof eval promote`"
            );
            Ok(ExitCode::SUCCESS)
        }
        EvalCommand::Promote(a) => {
            let p = adversarial::promote(&a.reviewed, &a.attestation, &a.reviewer_key, &a.golden)?;
            note!(
                "added {} approved item(s) to {} (key {}); {} rejected, {} still pending",
                p.added,
                a.golden.display(),
                p.key_id,
                p.rejected,
                p.pending
            );
            if p.added > 0 {
                note!("re-lock the golden set: `codeproof golden lock …`");
            }
            Ok(ExitCode::SUCCESS)
        }
        EvalCommand::SampleSize(a) => {
            let n = codeproof::accept::stats::required_sample_size(a.p, a.margin, a.confidence);
            say!("{n}");
            note!(
                "{n} independent items give a {}% Wilson interval with a half-width of at most {} at p = {} (centred on p only when p is 0.5). That is for one score: `eval compare` needs more or fewer, as the two models differ on more or fewer items",
                codeproof::accept::policy::percent(a.confidence),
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
            let signed_by = match (&a.human_attestation, &a.reviewer_key) {
                (Some(att), Some(key)) => {
                    let att = attest::load(att)?;
                    attest::require(&att, &a.human, attest::HUMAN_LABELS, key)?;
                    Some((att.key_id, att.signer))
                }
                _ => None,
            };
            // Whatever the names are: a link is the same file.
            if codeproof::output::same_file(&a.judge, &a.human) {
                anyhow::bail!(
                    "{} is given as --judge and as --human: a judge that is compared with itself always agrees. Give the labels of people as --human",
                    a.judge.display()
                );
            }
            let (judge, jd) = judge::load_labels(&a.judge)?;
            let (human, hd) = judge::load_labels(&a.human)?;
            let mut out = judge::calibrate(
                &a.subject,
                &judge::JudgeConfig {
                    name: a.name,
                    model: a.model,
                    rubric_sha256: digest(&a.rubric)?,
                    prompt_sha256: digest(&a.prompt)?,
                    pass_label: a.pass_label,
                    min_agreement: a.min_agreement,
                    min_calibration_n: Some(a.min_calibration_n),
                    confidence: None,
                    human_labels_signed_by: signed_by,
                },
                &judge,
                &jd,
                &human,
                &hd,
            )?;
            for s in &mut out.report.sources {
                let file = match s.kind.as_str() {
                    "judge-labels" => &a.judge,
                    "human-labels" => &a.human,
                    _ => continue,
                };
                s.path = file.to_string_lossy().into_owned();
            }
            if let Some(q) = &a.queue {
                let mut text = String::new();
                for item in &out.queue {
                    text.push_str(&serde_json::to_string(item)?);
                    text.push('\n');
                }
                write_file(q, text)?;
                note!(
                    "review queue: {} item(s) in {}",
                    out.queue.len(),
                    q.display()
                );
            }
            warn_of_copies(&out.report);
            finish(&out.report, a.output.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------

use codeproof::accept::import::{aegisq, formal, policy_engine};

#[derive(Debug, clap::Subcommand)]
pub enum ImportSource {
    /// AegisQ scan, probe, policy-check, bench or diff JSON (cryptographic
    /// inventory and post-quantum readiness)
    Aegisq(AegisqArgs),
    /// Kani, Prusti, Dafny, TLC or SMT solver output (formal evidence, within its scope)
    Formal(FormalArgs),
    /// OpenTelemetry spans (OTLP/JSON) as agent-trace JSONL for `eval agent`
    Otel(OtelArgs),
    /// OPA/Rego results: `conftest test -o json` or `opa eval --format json`
    Opa(PolicyEngineArgs),
    /// Kyverno PolicyReport / ClusterPolicyReport JSON
    Kyverno(PolicyEngineArgs),
}

#[derive(Debug, Args)]
pub struct PolicyEngineArgs {
    /// The result JSON
    pub file: PathBuf,
    /// Subject the result is about (default: the file name)
    #[arg(long)]
    pub subject: Option<String>,
    /// Evidence kind (default: static for results over files, observed for a
    /// PolicyReport read from a cluster)
    #[arg(long, value_enum)]
    pub evidence: Option<codeproof::accept::import::policy_engine::EvidenceOverride>,
    /// Full id of the commit whose files were checked (`git rev-parse
    /// HEAD`), which the result does not say. The gate then treats the
    /// report as stale for another commit; a strict gate needs it, unless
    /// the result was observed in a cluster
    #[arg(long)]
    pub commit: Option<String>,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct OtelArgs {
    /// OTLP/JSON file (one export document, or one per line)
    pub file: PathBuf,
    /// Write the trace JSONL here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct FormalArgs {
    /// The tool's text output (`cargo kani`, `cargo prusti`, `dafny verify`, `tlc`, `z3`/`cvc5`)
    pub file: PathBuf,
    #[arg(long, value_enum)]
    pub tool: formal::Tool,
    /// Subject the result is about (default: the file name)
    #[arg(long)]
    pub subject: Option<String>,
    /// Name in check ids for Prusti, Dafny, TLC and SMT (default: the subject)
    #[arg(long)]
    pub name: Option<String>,
    /// Specification, harness or model file the result is about; repeatable
    #[arg(long = "spec")]
    pub specs: Vec<PathBuf>,
    /// Full id of the commit that was checked (`git rev-parse HEAD`), which
    /// the tool's output does not say. The gate then treats the report as
    /// stale for another commit; a strict gate needs it
    #[arg(long)]
    pub commit: Option<String>,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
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
    /// Full id of the commit that was scanned (`git rev-parse HEAD`), which
    /// AegisQ does not record. The gate then treats a report for another
    /// commit of the repository as stale; for one the repository does not
    /// contain, only a strict gate does. For a scan, policy check or diff
    #[arg(long)]
    pub commit: Option<String>,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

fn import_policy_engine(p: PolicyEngineArgs, engine: policy_engine::Engine) -> Result<ExitCode> {
    let mut report = policy_engine::import(
        &p.file,
        &policy_engine::PolicyImportOptions {
            engine,
            subject: p.subject,
            evidence: p.evidence,
        },
    )?;
    if let Some(c) = &p.commit {
        codeproof::accept::gate::state_commit(&mut report, c)?;
    }
    finish(&report, p.output.as_deref())
}

pub fn run_import(src: ImportSource) -> Result<ExitCode> {
    let a = match src {
        ImportSource::Aegisq(a) => a,
        ImportSource::Opa(p) => return import_policy_engine(p, policy_engine::Engine::Opa),
        ImportSource::Kyverno(p) => {
            return import_policy_engine(p, policy_engine::Engine::Kyverno);
        }
        ImportSource::Otel(o) => {
            let text = std::fs::read_to_string(&o.file)
                .with_context(|| format!("Failed to read {}", o.file.display()))?;
            let converted = codeproof::accept::eval::otel::convert(&text)?;
            let mut out = String::new();
            for r in &converted.runs {
                out.push_str(&serde_json::to_string(r)?);
                out.push('\n');
            }
            match &o.output {
                Some(p) => write_file(p, out)?,
                None => print!("{}", crate::term::for_stdout(&out)),
            }
            note!(
                "{} span(s) -> {} run(s)",
                converted.spans,
                converted.runs.len()
            );
            for n in converted.notes.iter().chain(&converted.limits) {
                note!("note: {n}");
            }
            return Ok(ExitCode::SUCCESS);
        }
        ImportSource::Formal(f) => {
            let mut report = formal::import(
                &f.file,
                &formal::FormalOptions {
                    tool: f.tool,
                    subject: f.subject,
                    name: f.name,
                    specs: f.specs,
                },
            )?;
            if let Some(c) = &f.commit {
                codeproof::accept::gate::state_commit(&mut report, c)?;
            }
            return finish(&report, f.output.as_deref());
        }
    };
    let report = aegisq::import(
        &a.file,
        &aegisq::ImportOptions {
            per_finding: a.per_finding,
            max_age_days: a.max_age_days,
            strict: a.strict,
            commit: a.commit,
        },
    )?;
    // An inventory (every check `info`) is a successful import, not an
    // inconclusive one: release policies decide on its counts.
    let mut verdicts = report.checks.iter().map(|c| c.verdict);
    if !report.checks.is_empty() && verdicts.all(|v| v == CheckVerdict::Info) {
        write_report(&report, a.output.as_deref())?;
        note!(
            "imported: an inventory, which says neither pass nor fail (verdict {} in the report); a rule with a `metric` decides on its counts",
            report.verdict.label()
        );
        return Ok(ExitCode::SUCCESS);
    }
    finish(&report, a.output.as_deref())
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
        .canonical()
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
    #[arg(long, default_value_t = 0.02, value_parser = limit(Limit::Drop), allow_negative_numbers = true)]
    pub max_drop: f64,
    /// Confidence level of the drift intervals
    #[arg(long, default_value_t = 0.95, value_parser = limit(Limit::Confidence), allow_negative_numbers = true)]
    pub confidence: f64,
    /// This run's 1-based index in a series of monitoring runs against the
    /// same baseline; widens the interval so the series stays at
    /// `--confidence` overall
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    pub look: Option<u32>,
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
            look: a.look,
        },
    );
    if let (Some(path), None) = (&a.incident, &out.incident)
        && path.exists()
    {
        // The record may be all there is of an open incident: said, not
        // removed.
        note!(
            "note: this run confirms no regression, and {} is from an earlier one",
            path.display()
        );
    }
    for l in &out.report.limitations {
        if l.starts_with("the baseline ") {
            note!("warning: {l}");
        }
    }
    if let (Some(path), Some(inc)) = (&a.incident, &out.incident) {
        write_or_print(
            &format!("{}\n", serde_json::to_string_pretty(inc)?),
            Some(path),
        )?;
        note!(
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
            let dropped = golden::dropped(&lock, &l)?;
            write_file(&lock, format!("{}\n", serde_json::to_string_pretty(&l)?))?;
            note!(
                "locked {} file(s) in {}; add it and the files to the policy's [protect].paths",
                l.files.len(),
                lock.display()
            );
            if !dropped.is_empty() {
                note!(
                    "warning: {} file(s) that were locked there no longer are, and are not checked any more: {}. Name every file of the set to keep them",
                    dropped.len(),
                    dropped.join(", ")
                );
            }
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
    /// Check a Kubernetes object list or a Terraform plan, as JSON (static evidence)
    Manifests {
        /// `kubectl … -o json` output or `terraform show -json` output
        manifest: PathBuf,
        /// Subject name (default: the file name)
        #[arg(long)]
        name: Option<String>,
        /// Kubernetes rule to report as info instead of judging; repeatable
        #[arg(long = "skip")]
        skip: Vec<String>,
        /// Fail images pinned by tag only (default: a tag other than latest passes)
        #[arg(long)]
        require_digest: bool,
        /// Port that may be open to the internet in a Terraform plan; repeatable
        #[arg(long = "allow-open-port")]
        allow_open_ports: Vec<u16>,
        /// ICMP, which has no ports, may be open to the internet in a
        /// Terraform plan (`ping` uses it)
        #[arg(long)]
        allow_open_icmp: bool,
        /// Live state (`kubectl get … -o json`) to compare the manifest with
        /// (observed drift)
        #[arg(long)]
        live: Option<PathBuf>,
        /// Full id of the commit the plan or manifests were made from (`git
        /// rev-parse HEAD`), which they do not say. The gate then treats the
        /// report as stale for another commit; a strict gate needs it
        #[arg(long)]
        commit: Option<String>,
        /// Write the acceptance report here (default: stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

pub fn run_infra(cmd: InfraCommand) -> Result<ExitCode> {
    match cmd {
        InfraCommand::Probe { probes, output } => {
            let (file, digest) = codeproof::accept::infra::load(&probes)?;
            let report = codeproof::accept::infra::run_probes(&file, &digest, &probes)?;
            finish(&report, output.as_deref())
        }
        InfraCommand::Manifests {
            manifest,
            name,
            skip,
            require_digest,
            allow_open_ports,
            allow_open_icmp,
            live,
            commit,
            output,
        } => {
            let opts = codeproof::accept::manifests::ManifestOptions {
                skip: skip.into_iter().collect(),
                require_digest,
                allow_open_ports: allow_open_ports.into_iter().collect(),
                allow_open_icmp,
            };
            let mut report = match &live {
                Some(l) => codeproof::accept::manifests::check_with_live(
                    &manifest,
                    l,
                    name.as_deref(),
                    &opts,
                )?,
                None => codeproof::accept::manifests::check(&manifest, name.as_deref(), &opts)?,
            };
            if let Some(c) = &commit {
                codeproof::accept::gate::state_commit(&mut report, c)?;
            }
            finish(&report, output.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// attest
// ---------------------------------------------------------------------------

#[derive(Debug, clap::Subcommand)]
pub enum AttestCommand {
    /// Sign a file's exact bytes for a purpose (detached Ed25519 attestation)
    Sign {
        /// The file to attest
        file: PathBuf,
        /// What the signature vouches for: `human-labels`, `golden-additions`, …
        #[arg(long)]
        purpose: String,
        /// Ed25519 private key PEM
        #[arg(long)]
        key: PathBuf,
        /// Who is signing (recorded, not verified)
        #[arg(long)]
        signer: Option<String>,
        /// Where to write the attestation (default: `<file>.att.json`)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Verify an attestation against a file and a public key (exit 0 valid, 1 not)
    Verify {
        file: PathBuf,
        #[arg(long)]
        purpose: String,
        /// Ed25519 public key PEM
        #[arg(long)]
        key: PathBuf,
        /// The attestation (default: `<file>.att.json`)
        #[arg(long)]
        attestation: Option<PathBuf>,
    },
    /// Sign an evaluation report as an in-toto statement (DSSE envelope):
    /// the report's bytes, its datasets, the runner's digest and the seeds
    EvalRun {
        /// The acceptance report the run produced
        report: PathBuf,
        /// Runner Ed25519 private key PEM
        #[arg(long)]
        key: PathBuf,
        /// Runner binary or script to record by digest; repeatable
        #[arg(long = "runner")]
        runners: Vec<PathBuf>,
        /// Seed the runner used; repeatable
        #[arg(long = "seed")]
        seeds: Vec<String>,
        /// Where to write the envelope (default: `<report>.intoto.json`)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Verify an evaluation-run envelope against a public key and the report
    /// (exit 0 valid, 1 not)
    VerifyEvalRun {
        report: PathBuf,
        /// Ed25519 public key PEM
        #[arg(long)]
        key: PathBuf,
        /// The envelope (default: `<report>.intoto.json`)
        #[arg(long)]
        envelope: Option<PathBuf>,
    },
}

fn default_intoto(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".intoto.json");
    PathBuf::from(s)
}

fn default_att(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".att.json");
    PathBuf::from(s)
}

pub fn run_attest(cmd: AttestCommand) -> Result<ExitCode> {
    match cmd {
        AttestCommand::Sign {
            file,
            purpose,
            key,
            signer,
            output,
        } => {
            let att = attest::sign(&file, &purpose, &key, signer)?;
            let out = output.unwrap_or_else(|| default_att(&file));
            write_file(&out, format!("{}\n", serde_json::to_string_pretty(&att)?))?;
            note!(
                "attested {} ({}) for {purpose} with key {} in {}",
                file.display(),
                att.file_digest,
                att.key_id,
                out.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        AttestCommand::EvalRun {
            report,
            key,
            runners,
            seeds,
            output,
        } => {
            let st = attest::eval_run_statement(
                &report,
                &attest::EvalRunInputs {
                    runner_files: runners,
                    seeds,
                },
            )?;
            let env = attest::sign_dsse(&st, &key)?;
            let out = output.unwrap_or_else(|| default_intoto(&report));
            write_file(&out, format!("{}\n", serde_json::to_string_pretty(&env)?))?;
            note!(
                "signed eval-run statement for {} with key {} in {}",
                report.display(),
                env.signatures[0].keyid,
                out.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        AttestCommand::VerifyEvalRun {
            report,
            key,
            envelope,
        } => {
            let path = envelope.unwrap_or_else(|| default_intoto(&report));
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("Failed to read {}", path.display()))?;
            let env: attest::DsseEnvelope = serde_json::from_str(&raw)
                .with_context(|| format!("{} is not a DSSE envelope", path.display()))?;
            match attest::verify_dsse(&env, &key, Some(&report))? {
                Ok(st) => {
                    let remote = &st["predicate"]["remote"];
                    say!(
                        "VALID: {} signed as an evaluation run{}",
                        report.display(),
                        if remote["worker_attested"] == false {
                            " (ComputeMesh worker: unsigned at the worker)"
                        } else {
                            ""
                        }
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(why) => {
                    say!("INVALID: {why}");
                    Ok(ExitCode::from(1))
                }
            }
        }
        AttestCommand::Verify {
            file,
            purpose,
            key,
            attestation,
        } => {
            let att = attest::load(&attestation.unwrap_or_else(|| default_att(&file)))?;
            match attest::verify(&att, &file, &purpose, &key)? {
                Ok(()) => {
                    say!(
                        "VALID: {} attested for {purpose} by key {}{}",
                        file.display(),
                        att.key_id,
                        att.signer
                            .map(|s| format!(" (named {s} in the file, which is not signed)"))
                            .unwrap_or_default()
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(why) => {
                    say!("INVALID: {why}");
                    Ok(ExitCode::from(1))
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// remediation
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct RemediationArgs {
    /// The decision that blocked or escalated the original change
    #[arg(long)]
    pub original: PathBuf,
    /// The fresh decision about the fix
    #[arg(long)]
    pub fresh: PathBuf,
    /// Public key the gate signs decisions with
    #[arg(long)]
    pub gate_key: PathBuf,
    /// Public key of whoever proposed the fix; repeatable
    #[arg(long = "proposer-key")]
    pub proposer_keys: Vec<PathBuf>,
    /// The repository of the change, with its history: shows whether a base
    /// that has moved since the original decision hides some of the change
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// Write the acceptance report here (default: stdout)
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

pub fn run_remediation(a: RemediationArgs) -> Result<ExitCode> {
    let load = |p: &Path| -> Result<Decision> {
        let raw = fs::read(p).with_context(|| format!("Failed to read {}", p.display()))?;
        codeproof::schemas::read_signed("decision", &raw)
            .with_context(|| format!("{} is not a decision record", p.display()))
    };
    let (o, f) = (load(&a.original)?, load(&a.fresh)?);
    let report = codeproof::accept::remediation::reevaluate_in(
        &codeproof::accept::remediation::RemediationInput {
            original: &o,
            original_path: &a.original,
            fresh: &f,
            fresh_path: &a.fresh,
            gate_key: &a.gate_key,
            proposer_keys: &a.proposer_keys,
        },
        Some(&a.repo),
    )?;
    finish(&report, a.output.as_deref())
}

// ---------------------------------------------------------------------------
// pack (evaluation marketplace)
// ---------------------------------------------------------------------------

use codeproof::accept::pack;

#[derive(Debug, clap::Subcommand)]
pub enum PackCommand {
    /// Build a bundle from a pack directory (with codeproof-pack.toml)
    Build {
        dir: PathBuf,
        /// Where to write the bundle (default: `<name>-<version>.cpack.json` in the current directory)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Sign a bundle as its publisher (writes `<bundle>.att.json`)
    Sign {
        bundle: PathBuf,
        /// Ed25519 private key PEM
        #[arg(long)]
        key: PathBuf,
        /// Publisher name (recorded, not verified)
        #[arg(long)]
        publisher: Option<String>,
    },
    /// Write a catalogue of the signed bundles in a directory
    Index {
        dir: PathBuf,
        /// Catalogue name
        #[arg(long)]
        name: Option<String>,
        /// Where to write it (default: `<dir>/index.json`)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// List packs in a catalogue (local path or https URL)
    Search {
        #[arg(long)]
        index: String,
        /// Text to match in names and summaries, or a kind
        query: Option<String>,
    },
    /// Install a pack from a catalogue after checking digest, signature and licence
    Install {
        /// `name` (newest release) or `name@version`
        spec: String,
        #[arg(long)]
        index: String,
        /// Trusted publisher public key, or a directory of them; repeatable
        #[arg(long = "trust", required = true)]
        trust: Vec<PathBuf>,
        /// Licence (SPDX) you accept; repeatable
        #[arg(long = "allow-licence")]
        allow_licence: Vec<String>,
        /// Accept any licence (still recorded in the lock)
        #[arg(long)]
        accept_any_licence: bool,
        /// Project root (default: current directory)
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    /// Re-check installed packs as acceptance evidence (`pack.<name>@<version>.*`)
    Verify {
        #[arg(long = "trust")]
        trust: Vec<PathBuf>,
        #[arg(long = "allow-licence")]
        allow_licence: Vec<String>,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Write the acceptance report here (default: stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

pub fn run_pack(cmd: PackCommand) -> Result<ExitCode> {
    match cmd {
        PackCommand::Build { dir, output } => {
            let b = pack::build(&dir)?;
            let out = output.unwrap_or_else(|| PathBuf::from(pack::bundle_file_name(&b)));
            write_file(&out, format!("{}\n", serde_json::to_string_pretty(&b)?))?;
            note!(
                "built {} {} ({} file(s), {}) in {}; sign it with `codeproof pack sign`",
                b.manifest.pack.name,
                b.manifest.pack.version,
                b.files.len(),
                b.content_digest,
                out.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        PackCommand::Sign {
            bundle,
            key,
            publisher,
        } => {
            pack::load_bundle_bytes(
                &fs::read(&bundle)
                    .with_context(|| format!("Failed to read {}", bundle.display()))?,
            )?;
            let att = attest::sign(&bundle, pack::PURPOSE, &key, publisher)?;
            let out = pack::att_path(&bundle);
            write_file(&out, format!("{}\n", serde_json::to_string_pretty(&att)?))?;
            note!(
                "signed {} with key {} in {}",
                bundle.display(),
                att.key_id,
                out.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        PackCommand::Index { dir, name, output } => {
            let idx = pack::index(&dir, name)?;
            let out = output.unwrap_or_else(|| dir.join("index.json"));
            write_file(&out, format!("{}\n", serde_json::to_string_pretty(&idx)?))?;
            note!("indexed {} pack(s) in {}", idx.packs.len(), out.display());
            Ok(ExitCode::SUCCESS)
        }
        PackCommand::Search { index, query } => {
            let idx = pack::load_index(&index)?;
            let hits = pack::search(&idx, query.as_deref());
            for e in &hits {
                say!(
                    "{:<32} {:<10} {:<24} {:<14} {}",
                    e.name,
                    e.version,
                    e.kinds.join(","),
                    e.licence,
                    e.summary.as_deref().unwrap_or("")
                );
            }
            note!("{} pack(s)", hits.len());
            Ok(ExitCode::SUCCESS)
        }
        PackCommand::Install {
            spec,
            index,
            trust,
            allow_licence,
            accept_any_licence,
            root,
        } => {
            let trusted = pack::trusted_keys(&trust)?;
            let lic = pack::LicencePolicy {
                allowed: allow_licence.into_iter().collect(),
                any: accept_any_licence,
            };
            let i = pack::install(&root, &index, &spec, &trusted, &lic)?;
            note!(
                "installed {} {} ({}, key {}) in {}; recorded in {}",
                i.entry.name,
                i.entry.version,
                i.entry.licence,
                i.entry.publisher_key_id,
                i.dir.display(),
                pack::LOCK_FILE
            );
            // Who names a version means it.
            if !spec.contains('@')
                && let Some(newer) = pack::newer_installed(&root, &i.entry)?
            {
                note!(
                    "warning: {} {newer} is installed already and is newer: the index lists nothing newer than {}, so it may be out of date or leave a release out. Both versions stay installed; to ask for the older one, name it: {}@{}",
                    i.entry.name,
                    i.entry.version,
                    i.entry.name,
                    i.entry.version
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        PackCommand::Verify {
            trust,
            allow_licence,
            root,
            output,
        } => {
            let trusted = pack::trusted_keys(&trust)?;
            let lic = (!allow_licence.is_empty()).then(|| pack::LicencePolicy {
                allowed: allow_licence.into_iter().collect(),
                any: false,
            });
            finish(
                &pack::verify(&root, &trusted, lic.as_ref())?,
                output.as_deref(),
            )
        }
    }
}

// ---------------------------------------------------------------------------
// v0.32: transparency log, policy layers, fleet reports
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum AuditExportFormat {
    /// One flat JSON object per line (time, kind, outcome, subject, hashes)
    Siem,
    /// The entries as stored, one per line
    Jsonl,
}

#[derive(Debug, clap::Subcommand)]
pub enum AuditCommand {
    /// Append a decision, approval, revocation or policy record to the log
    Append {
        log: PathBuf,
        /// decision, approval, revocation or policy
        #[arg(long)]
        kind: String,
        /// The record (JSON)
        record: PathBuf,
    },
    /// Check every hash and link; with --checkpoint, also that no entry
    /// was removed since it was signed (exit 0 valid, 1 not)
    VerifyLog {
        log: PathBuf,
        #[arg(long, requires = "key")]
        checkpoint: Option<PathBuf>,
        /// Public key the checkpoint must be signed with
        #[arg(long, requires = "checkpoint")]
        key: Option<PathBuf>,
        /// Key revocation list: a checkpoint, witness or logged record
        /// signed by (or relying on) a revoked key fails
        #[arg(long)]
        revoked: Option<PathBuf>,
        /// Public key of a trusted witness; repeatable. How many of them
        /// signed is said; how many must is set with --witnesses
        #[arg(long = "witness-key", requires = "checkpoint")]
        witness_keys: Vec<PathBuf>,
        /// How many distinct trusted witnesses must have countersigned the
        /// checkpoint
        #[arg(long, default_value_t = 0, requires = "checkpoint")]
        witnesses: usize,
        /// Keyring: the checkpoint key must hold the role `log`, and only
        /// witness keys holding `witness` count, each at its signing time
        #[arg(long, requires = "checkpoint")]
        keyring: Option<PathBuf>,
    },
    /// Sign the log's current head and size
    Checkpoint {
        log: PathBuf,
        #[arg(long)]
        sign_key: PathBuf,
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Countersign a checkpoint as a witness, after checking that your own
    /// copy of the log holds its head (and, with --previous, still holds the
    /// checkpoint you countersigned before)
    Cosign {
        /// The witness's copy of the log
        log: PathBuf,
        /// The checkpoint to countersign
        #[arg(long)]
        checkpoint: PathBuf,
        /// The witness's private key
        #[arg(long)]
        sign_key: PathBuf,
        /// A checkpoint that this witness countersigned earlier: the new one
        /// must extend it. One without a valid signature of this witness is
        /// refused
        #[arg(long)]
        previous: Option<PathBuf>,
        /// A public key this witness signed with before its key changed: its
        /// signature on --previous counts too. May be repeated
        #[arg(long, requires = "previous")]
        former_key: Vec<PathBuf>,
        /// Write the countersigned checkpoint here (default: stdout)
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Export the log for a SIEM
    Export {
        log: PathBuf,
        #[arg(long, value_enum, default_value_t = AuditExportFormat::Siem)]
        format: AuditExportFormat,
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

fn load_checkpoint(p: &Path) -> Result<translog::Checkpoint> {
    serde_json::from_str::<translog::Checkpoint>(
        &fs::read_to_string(p).with_context(|| format!("Failed to read {}", p.display()))?,
    )
    .with_context(|| format!("{} is not a log checkpoint", p.display()))
}

pub fn run_audit(cmd: AuditCommand) -> Result<ExitCode> {
    match cmd {
        AuditCommand::Append { log, kind, record } => {
            let bytes = fs::read(&record)
                .with_context(|| format!("Failed to read {}", record.display()))?;
            if kind == "decision" {
                let d: Decision = codeproof::schemas::read_signed("decision", &bytes)
                    .with_context(|| format!("{} is not a decision record", record.display()))?;
                if !d.verify(None)? {
                    anyhow::bail!(
                        "{} does not match its decision digest: refusing to log it",
                        record.display()
                    );
                }
            }
            let e = translog::append(&log, &kind, &bytes)?;
            // It is in the log, whether or not anybody can be told.
            let _ = writeln!(std::io::stdout(), "appended entry {} ({})", e.seq, e.hash);
            if kind == "revocation" {
                let record: serde_json::Value = serde_json::from_slice(&bytes)?;
                note!("revoked: {}", translog::revoked_ids(&record).join(", "));
                for (field, id) in keys::named_only(&record).iter().take(20) {
                    note!("not revoked by this record: {id}, named in {field:?}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        AuditCommand::VerifyLog {
            log,
            checkpoint,
            key,
            revoked,
            witness_keys,
            witnesses,
            keyring,
        } => {
            if witnesses > witness_keys.len() {
                anyhow::bail!("--witnesses {witnesses} needs at least that many --witness-key");
            }
            let mut cp = match &checkpoint {
                Some(p) => Some(load_checkpoint(p)?),
                None => None,
            };
            if let (Some(c), Some(p)) = (&cp, &revoked)
                && keys::RevocationList::load(p)?.is_revoked(&c.key_id)
            {
                say!(
                    "INVALID: the checkpoint is signed by revoked key {}",
                    c.key_id
                );
                return Ok(ExitCode::from(1));
            }
            if let (Some(c), Some(p)) = (&cp, &revoked) {
                let list = keys::RevocationList::load(p)?;
                if let Some(w) = c.witnesses.iter().find(|w| list.is_revoked(&w.key_id)) {
                    say!("INVALID: witness key {} is revoked", w.key_id);
                    return Ok(ExitCode::from(1));
                }
            }
            if let (Some(c), Some(p)) = (&mut cp, &keyring) {
                let ring = keys::Keyring::load(p)?;
                if let Err(why) = ring.check(&c.key_id, "log", c.signed_at) {
                    say!("INVALID: checkpoint key: {why:#}");
                    return Ok(ExitCode::from(1));
                }
                let mut given = std::collections::BTreeMap::new();
                for k in &witness_keys {
                    given.insert(keys::key_id(k)?, k);
                }
                // Each signature by the time that it signs, and only by that:
                // nobody signs the list, so whoever edits the file can put
                // the same key with another time before it (1.0.0-rc.9 audit).
                c.witnesses.retain(|w| {
                    let id = w.key_id.to_ascii_lowercase();
                    let Some(k) = given.get(&id) else { return true };
                    let held = ring.check(&id, "witness", w.signed_at);
                    if let Err(why) = &held {
                        note!("not counting witness {}: {why:#}", k.display());
                    }
                    held.is_ok()
                });
            }
            let v = translog::verify_with(
                &log,
                &translog::VerifyOptions {
                    checkpoint: cp.as_ref().zip(key.as_deref()),
                    witness_keys: &witness_keys,
                    witnesses,
                },
            )?;
            if v.valid
                && let Some(p) = &revoked
            {
                // Every logged record, not just the checkpoint: a decision,
                // approval or policy signed by (or relying on) a revoked key
                // is not trusted, whenever it was logged (v1.0.0-rc.1).
                let list = keys::RevocationList::load(p)?;
                for e in translog::read(&log)?
                    .iter()
                    .filter(|e| e.kind != "revocation")
                {
                    let r: serde_json::Value =
                        serde_json::from_str(&e.record).unwrap_or(serde_json::Value::Null);
                    if let Some((what, id)) = translog::signing_keys(&r)
                        .into_iter()
                        .find(|(_, id)| list.is_revoked(id))
                    {
                        say!(
                            "INVALID: entry {} ({}) relies on revoked key {id} ({what})",
                            e.seq,
                            e.kind
                        );
                        return Ok(ExitCode::from(1));
                    }
                }
            }
            if v.valid {
                let entries = translog::read(&log)?;
                let mut held = v
                    .checkpoint
                    .map(|c| format!(", checkpoint {c} holds"))
                    .unwrap_or_default();
                if let Some(c) = cp.as_ref().filter(|_| !witness_keys.is_empty()) {
                    let (signed, given) = translog::countersigned(&entries, c, &witness_keys)?;
                    let required = match witnesses {
                        0 => "none".to_string(),
                        n => n.to_string(),
                    };
                    held.push_str(&format!(
                        ", {signed} of {given} given witnesses signed; {required} required"
                    ));
                    if witnesses == 0 && signed < given {
                        note!(
                            "warning: a missing witness changes nothing here: give --witnesses N to require some"
                        );
                    }
                }
                say!("VALID: {} entries{held}", v.entries);
                // Of a release that logged what `append` refuses now.
                let revoked = translog::revocations(&entries).into_keys();
                let revoked = revoked.filter(|id| keys::is_key_id(id)).collect();
                for e in entries.iter().filter(|e| e.kind == "revocation") {
                    let record = serde_json::from_str(&e.record).unwrap_or_default();
                    if let Some(field) = keys::unread(&record, &revoked) {
                        note!(
                            "entry {} has in {field:?} what may be a key, and no entry revokes it: append a revocation if it is one",
                            e.seq
                        );
                    }
                }
                Ok(ExitCode::SUCCESS)
            } else {
                say!("INVALID: {}", v.reason.unwrap_or_default());
                Ok(ExitCode::from(1))
            }
        }
        AuditCommand::Checkpoint {
            log,
            sign_key,
            output,
        } => {
            let c = translog::checkpoint(&log, &sign_key)?;
            write_or_print(
                &format!("{}\n", serde_json::to_string_pretty(&c)?),
                output.as_deref(),
            )?;
            Ok(ExitCode::SUCCESS)
        }
        AuditCommand::Cosign {
            log,
            checkpoint,
            sign_key,
            previous,
            former_key,
            output,
        } => {
            let cp = load_checkpoint(&checkpoint)?;
            let prev = match &previous {
                Some(p) => Some(load_checkpoint(p)?),
                None => None,
            };
            if let Some(p) = &prev {
                translog::witnessed_before(&log, p, &sign_key, &former_key)?;
            }
            let c = translog::cosign(&log, &cp, &sign_key, prev.as_ref())?;
            write_or_print(
                &format!("{}\n", serde_json::to_string_pretty(&c)?),
                output.as_deref(),
            )?;
            note!(
                "witnessed {} entries at {} ({} witness signature(s))",
                c.size,
                c.head,
                c.witnesses.len()
            );
            Ok(ExitCode::SUCCESS)
        }
        AuditCommand::Export {
            log,
            format,
            output,
        } => {
            let entries = translog::read(&log)?;
            if let Err(why) = translog::verify_entries(&entries) {
                anyhow::bail!("{} does not verify: {why}", log.display());
            }
            let lines: Vec<String> = match format {
                AuditExportFormat::Siem => translog::siem_lines(&entries)
                    .iter()
                    .map(|v| v.to_string())
                    .collect(),
                AuditExportFormat::Jsonl => entries
                    .iter()
                    .map(serde_json::to_string)
                    .collect::<Result<_, _>>()?,
            };
            let mut text = lines.join("\n");
            if !text.is_empty() {
                text.push('\n');
            }
            write_or_print(&text, output.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum PolicyCommand {
    /// Merge policy layers (outermost first) into one policy, refusing any
    /// layer that loosens the ones above it
    Resolve {
        /// Policy files, org first, repository last
        #[arg(required = true)]
        layers: Vec<PathBuf>,
        /// Public key every layer but the last must be signed with
        #[arg(long)]
        layer_key: Option<PathBuf>,
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
}

pub fn run_policy(cmd: PolicyCommand) -> Result<ExitCode> {
    match cmd {
        PolicyCommand::Resolve {
            layers,
            layer_key,
            output,
        } => {
            let (repo, bases) = layers.split_last().context("no layers")?;
            let repo = Policy::load(repo)?;
            if let Some(k) = &layer_key {
                policy_layers::resolve(bases, k, &repo.policy)?;
            } else if !bases.is_empty() {
                note!("warning: base layers are not checked for a signature (no --layer-key)");
            }
            let mut all = Vec::new();
            for b in bases {
                all.push(Policy::load(b)?.policy);
            }
            all.push(repo.policy);
            let merged = policy_layers::merge_all(&all)?;
            let mut text = toml::to_string_pretty(&merged)?;
            if let Err(e) = policy_layers::merge_all_for(&all, true) {
                // In one file nothing tells which layer states the level.
                let why = format!(
                    "gate with --base-policy, not with this output, if the gate has --strict, which refuses these layers: {e}"
                );
                note!("warning: {why}");
                // Whoever has only the file is told, too.
                let lines = why.lines().map(crate::term::sanitize);
                text.insert_str(0, &lines.map(|l| format!("# {l}\n")).collect::<String>());
            }
            if merged.policy.correcting_rules.is_some() || !merged.policy.correcting_for.is_empty()
            {
                // The policy format has no field for it.
                note!(
                    "warning: gate with --base-policy, not with this output: a base layer sets `multiplicity`, and with it `require_all_checks_pass` or a rule without a `metric`, and in one file nothing tells its rules from those of a lower layer, whose bounds would then count as the correction"
                );
            }
            // The merged policy must load as a policy in its own right.
            Policy::parse(&text).context("the merged policy does not validate")?;
            write_or_print(&text, output.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum FleetCommand {
    /// Aggregate the stored reports of many repositories
    Report {
        /// File listing `<name> <directory of reports>`, one per line
        #[arg(long)]
        repos: PathBuf,
        #[arg(long, value_enum, default_value_t = TextOrJson::Markdown)]
        format: TextOrJson,
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// Transparency log: order reports by the logged decisions citing them
        #[arg(long)]
        log: Option<PathBuf>,
        /// Public key report seals are signed with: order signed reports by
        /// their signed time (ignored for ordering when --log is given)
        #[arg(long)]
        evidence_key: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TextOrJson {
    Markdown,
    Json,
}

pub fn run_fleet(cmd: FleetCommand) -> Result<ExitCode> {
    let FleetCommand::Report {
        repos,
        format,
        output,
        log,
        evidence_key,
    } = cmd;
    let f = fleet::fleet_report_with(&repos, &fleet::FleetOptions { log, evidence_key })?;
    let text = match format {
        TextOrJson::Markdown => fleet::render_markdown(&f),
        TextOrJson::Json => {
            for r in &f.repositories {
                for note in &r.notes {
                    note!(
                        "{}: newer than the latest here, and not here: {note}",
                        r.name
                    );
                }
            }
            format!("{}\n", serde_json::to_string_pretty(&f)?)
        }
    };
    write_or_print(&text, output.as_deref())?;
    Ok(ExitCode::SUCCESS)
}
