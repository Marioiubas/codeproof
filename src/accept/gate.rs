//! Deployment gates: turn a policy evaluation into accept, block or escalate,
//! with policy protection and a signed decision record.
//!
//! Policy protection has two parts, both supplied by the pipeline rather than
//! by the change under evaluation:
//!
//! * `expected_policy_digest`: the digest the pipeline pinned. A policy file
//!   whose bytes differ is a block, so a change cannot loosen its own gate by
//!   editing the policy it is evaluated against.
//! * `changed_paths`: the files the change touches. Touching the policy file
//!   or any `[protect].paths` glob (golden data, gate configuration) is a
//!   block unless an approval signed by a separate key covers exactly those
//!   changes.

use super::evidence::{AcceptanceReport, SourceRef, Subject, sha256_hex};
use super::policy::{LoadedPolicy, OnInconclusive, RuleOutcome, RuleResult, evaluate};
use anyhow::{Context, Result};
use globset::{Glob, GlobSetBuilder};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DECISION_SCHEMA_VERSION: &str = "1.0.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Accept,
    Block,
    Escalate,
}

impl Outcome {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Accept => "ACCEPT",
            Self::Block => "BLOCK",
            Self::Escalate => "ESCALATE",
        }
    }
    /// 0 accept, 1 block, 3 escalate (same codes as PASS/FAIL/INCONCLUSIVE).
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Accept => 0,
            Self::Block => 1,
            Self::Escalate => 3,
        }
    }
}

/// A signed approval for changes to protected paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub policy_digest: String,
    /// `sha256:` over the sorted protected paths the approval covers, one per line.
    pub changes_digest: String,
    pub approved_by: String,
    pub key_id: String,
    pub signature_hex: String,
}

impl Approval {
    pub fn message(policy_digest: &str, changes_digest: &str) -> String {
        format!("codeproof-approval:v1:{policy_digest}:{changes_digest}")
    }
}

pub fn changes_digest(paths: &[String]) -> String {
    let mut sorted = paths.to_vec();
    sorted.sort();
    sorted.dedup();
    format!("sha256:{}", sha256_hex(sorted.join("\n").as_bytes()))
}

#[derive(Debug, Clone, Default)]
pub struct GateOptions {
    pub expected_policy_digest: Option<String>,
    /// Repository-relative paths the change modifies, when known.
    pub changed_paths: Option<Vec<String>>,
    /// Repository-relative path of the policy file, so editing it counts as
    /// a protected change.
    pub policy_repo_path: Option<String>,
    pub approval: Option<Approval>,
    pub approver_key: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Protection {
    pub outcome: RuleOutcome,
    pub policy_digest_pinned: bool,
    pub changed_paths_checked: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected_changes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// Key id of the verified approval signature (absent in decisions made
    /// before v0.13, and when no approval was needed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyRef {
    pub name: String,
    pub version: String,
    pub digest: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature_hex: String,
}

/// The record of one gate decision. `decision_digest` covers every other
/// field except `signature`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub schema_version: String,
    pub tool_version: String,
    pub decided_at: Timestamp,
    pub outcome: Outcome,
    pub policy: PolicyRef,
    pub subjects: Vec<Subject>,
    pub sources: Vec<SourceRef>,
    pub protection: Protection,
    pub rules: Vec<RuleResult>,
    pub reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub decision_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<DecisionSignature>,
}

impl Decision {
    pub fn compute_digest(&self) -> Result<String> {
        let mut copy = self.clone();
        copy.decision_digest = String::new();
        copy.signature = None;
        Ok(format!(
            "sha256:{}",
            sha256_hex(serde_json::to_string(&copy)?.as_bytes())
        ))
    }

    pub fn seal(&mut self) -> Result<()> {
        self.decision_digest = self.compute_digest()?;
        Ok(())
    }

    pub fn sign(&mut self, key: &Path) -> Result<()> {
        self.signature = None;
        self.seal()?;
        let (key_id, sig) =
            crate::artifact::sign_message_ed25519(self.decision_digest.as_bytes(), key)?;
        self.signature = Some(DecisionSignature {
            algorithm: "ed25519".into(),
            key_id,
            signature_hex: sig,
        });
        Ok(())
    }

    /// True when the digest matches the content and, if a key is given, the
    /// signature verifies against it.
    pub fn verify(&self, key: Option<&Path>) -> Result<bool> {
        if self.compute_digest()? != self.decision_digest {
            return Ok(false);
        }
        match (key, &self.signature) {
            (None, _) => Ok(true),
            (Some(_), None) => Ok(false),
            (Some(k), Some(sig)) => crate::artifact::verify_message_ed25519(
                self.decision_digest.as_bytes(),
                &sig.key_id,
                &sig.signature_hex,
                k,
            ),
        }
    }
}

fn check_protection(policy: &LoadedPolicy, opts: &GateOptions) -> Result<Protection> {
    let mut p = Protection {
        outcome: RuleOutcome::Satisfied,
        policy_digest_pinned: opts.expected_policy_digest.is_some(),
        changed_paths_checked: opts.changed_paths.is_some(),
        protected_changes: vec![],
        approved_by: None,
        approver_key_id: None,
        reasons: vec![],
    };
    if let Some(expected) = &opts.expected_policy_digest {
        let expected = if expected.starts_with("sha256:") {
            expected.clone()
        } else {
            format!("sha256:{expected}")
        };
        if expected != policy.digest {
            p.outcome = RuleOutcome::Violated;
            p.reasons.push(format!(
                "policy digest {} does not match the pinned {expected}",
                policy.digest
            ));
        }
    }
    if let Some(changed) = &opts.changed_paths {
        let mut b = GlobSetBuilder::new();
        for pat in &policy.policy.protect.paths {
            b.add(Glob::new(pat).with_context(|| format!("invalid [protect] glob `{pat}`"))?);
        }
        let set = b.build()?;
        let policy_path = opts.policy_repo_path.as_deref().map(normalise);
        let hits: Vec<String> = changed
            .iter()
            .map(|c| normalise(c))
            .filter(|c| set.is_match(c) || policy_path.as_deref() == Some(c.as_str()))
            .collect();
        if !hits.is_empty() {
            p.protected_changes = hits.clone();
            match approval_status(policy, opts, &hits)? {
                Ok((by, key_id)) => {
                    p.approved_by = Some(by);
                    p.approver_key_id = Some(key_id);
                }
                Err(why) => {
                    p.outcome = RuleOutcome::Violated;
                    p.reasons.push(format!(
                        "the change modifies protected paths ({}) and {why}",
                        hits.join(", ")
                    ));
                }
            }
        }
    }
    Ok(p)
}

fn approval_status(
    policy: &LoadedPolicy,
    opts: &GateOptions,
    hits: &[String],
) -> Result<std::result::Result<(String, String), String>> {
    let Some(a) = &opts.approval else {
        return Ok(Err("no approval was supplied".into()));
    };
    let Some(key) = &opts.approver_key else {
        return Ok(Err(
            "no approver public key was supplied to check the approval".into(),
        ));
    };
    if a.policy_digest != policy.digest {
        return Ok(Err("the approval is for a different policy".into()));
    }
    let want = changes_digest(hits);
    if a.changes_digest != want {
        return Ok(Err(
            "the approval does not cover exactly these protected changes".into(),
        ));
    }
    let msg = Approval::message(&a.policy_digest, &a.changes_digest);
    if !crate::artifact::verify_message_ed25519(msg.as_bytes(), &a.key_id, &a.signature_hex, key)? {
        return Ok(Err("the approval signature does not verify".into()));
    }
    Ok(Ok((a.approved_by.clone(), a.key_id.clone())))
}

fn normalise(p: &str) -> String {
    p.trim_start_matches("./").replace('\\', "/")
}

/// Evaluates the policy and protection and returns a sealed decision.
pub fn decide(
    policy: &LoadedPolicy,
    reports: &[AcceptanceReport],
    opts: &GateOptions,
) -> Result<Decision> {
    let protection = check_protection(policy, opts)?;
    let rules = evaluate(&policy.policy, reports);

    let mut reasons = Vec::new();
    let mut warnings = Vec::new();
    if reports.is_empty() {
        reasons.push("no evidence reports were supplied".into());
    }
    if !protection.policy_digest_pinned {
        warnings.push(
            "policy digest was not pinned (--policy-digest): the policy file is trusted as found"
                .into(),
        );
    }
    if !protection.changed_paths_checked {
        warnings.push(
            "changed paths were not supplied (--diff or --changed-files): protected-path edits were not checked"
                .into(),
        );
    }
    reasons.extend(protection.reasons.iter().cloned());
    for r in &rules {
        if r.outcome != RuleOutcome::Satisfied {
            for why in &r.reasons {
                reasons.push(format!("[{}] {why}", r.rule));
            }
        }
    }

    let any_violated = protection.outcome == RuleOutcome::Violated
        || rules.iter().any(|r| r.outcome == RuleOutcome::Violated);
    let any_unresolved =
        reports.is_empty() || rules.iter().any(|r| r.outcome == RuleOutcome::Unresolved);
    let outcome = if any_violated {
        Outcome::Block
    } else if any_unresolved {
        match policy.policy.policy.on_inconclusive {
            OnInconclusive::Escalate => Outcome::Escalate,
            OnInconclusive::Block => Outcome::Block,
        }
    } else {
        Outcome::Accept
    };

    let mut d = Decision {
        schema_version: DECISION_SCHEMA_VERSION.into(),
        tool_version: env!("CARGO_PKG_VERSION").into(),
        decided_at: Timestamp::now(),
        outcome,
        policy: PolicyRef {
            name: policy.policy.policy.name.clone(),
            version: policy.policy.policy.version.clone(),
            digest: policy.digest.clone(),
            path: policy.path.clone(),
        },
        subjects: reports.iter().map(|r| r.subject.clone()).collect(),
        sources: reports.iter().flat_map(|r| r.sources.clone()).collect(),
        protection,
        rules,
        reasons,
        warnings,
        decision_digest: String::new(),
        signature: None,
    };
    d.seal()?;
    Ok(d)
}

/// Repository-relative paths changed since `base_ref`, including committed,
/// staged, unstaged and untracked files.
pub fn changed_paths_since(root: &Path, base_ref: &str) -> Result<Vec<String>> {
    let base = crate::git::resolve_commit(root, base_ref)?;
    let mut out = Vec::new();
    for args in [
        vec![
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            base.as_str(),
            "--",
        ],
        vec!["ls-files", "-z", "--others", "--exclude-standard"],
    ] {
        let o = crate::git::hardened_git(root)
            .args(&args)
            .output()
            .with_context(|| format!("failed to run git {}", args.join(" ")))?;
        if !o.status.success() {
            anyhow::bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&o.stderr).trim()
            );
        }
        for path in String::from_utf8_lossy(&o.stdout).split('\0') {
            if path.is_empty() {
                continue;
            }
            // `-z` output is never quoted. A leading quote means git quoted the
            // path anyway, so it cannot be matched against the protect globs:
            // fail closed rather than let it slip past them.
            if path.starts_with('"') {
                anyhow::bail!("git reported a quoted path that cannot be checked: {path}");
            }
            out.push(path.to_string());
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Human-readable decision summary.
pub fn render_decision(d: &Decision) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "Gate decision: {}  (policy {} v{}, {})\n",
        d.outcome.label(),
        d.policy.name,
        d.policy.version,
        d.policy.digest
    ));
    for subj in &d.subjects {
        s.push_str(&format!(
            "  subject: {} {}{}\n",
            subj.kind.label(),
            subj.name,
            subj.digest
                .as_deref()
                .map(|x| format!(" ({x})"))
                .unwrap_or_default()
        ));
    }
    s.push_str(&format!(
        "  protection: {:?}{}\n",
        d.protection.outcome,
        d.protection
            .approved_by
            .as_deref()
            .map(|a| format!(" (protected changes approved by {a})"))
            .unwrap_or_default()
    ));
    for r in &d.rules {
        let mark = match r.outcome {
            RuleOutcome::Satisfied => "ok  ",
            RuleOutcome::Violated => "FAIL",
            RuleOutcome::Unresolved => "??  ",
        };
        s.push_str(&format!(
            "  [{mark}] {}  ({} check(s))\n",
            r.rule,
            r.matched_checks.len()
        ));
        for why in &r.reasons {
            s.push_str(&format!("         {why}\n"));
        }
    }
    for why in &d.protection.reasons {
        s.push_str(&format!("  protection: {why}\n"));
    }
    for w in &d.warnings {
        s.push_str(&format!("  warning: {w}\n"));
    }
    s.push_str(&format!("  decision digest: {}\n", d.decision_digest));
    s
}
