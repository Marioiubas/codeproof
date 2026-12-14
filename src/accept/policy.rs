//! Release policies: measurable acceptance criteria evaluated against
//! acceptance reports.
//!
//! A policy is a TOML file (conventionally `codeproof.policy.toml`) with a
//! `[policy]` table, `[[rules]]` and an optional `[protect]` table. Each rule
//! selects checks by id glob and states what they must show. A rule is
//! *satisfied*, *violated* or *unresolved*; unresolved means the evidence
//! could not settle it (missing, wrong kind, or an interval that straddles
//! the threshold) and is never treated as satisfied.

use super::evidence::{AcceptanceReport, Check, CheckVerdict, EvidenceKind, SubjectKind};
use crate::model::EvidenceLevel;
use anyhow::{Context, Result};
use globset::{Glob, GlobMatcher};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnInconclusive {
    /// Hand the decision to a person (exit 3).
    #[default]
    Escalate,
    /// Treat unresolved evidence as a block (exit 1).
    Block,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyMeta {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    /// Subject kinds this policy accepts; empty accepts any.
    #[serde(default)]
    pub subjects: Vec<SubjectKind>,
    #[serde(default)]
    pub on_inconclusive: OnInconclusive,
    /// Also require every check in the reports to pass, not only those the
    /// rules select.
    #[serde(default)]
    pub require_all_checks_pass: bool,
    /// Every evidence report must carry a seal signed by the key the gate
    /// is given with `--evidence-key`; anything else blocks.
    #[serde(default)]
    pub require_signed_evidence: bool,
}

fn default_version() -> String {
    "1".into()
}

fn one() -> usize {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Glob over check ids, e.g. `requirement.*` or `model.accuracy`.
    pub checks: String,
    /// Only consider checks from reports about this kind of subject.
    #[serde(default)]
    pub subject: Option<SubjectKind>,
    /// At least this many checks must match (missing evidence is unresolved).
    #[serde(default = "one")]
    pub min_checks: usize,
    /// Evidence kinds this rule accepts; empty accepts any kind.
    #[serde(default)]
    pub kinds: Vec<EvidenceKind>,
    /// Measurement or estimate metric to compare. Without it the rule
    /// requires each matched check's verdict to be PASS.
    #[serde(default)]
    pub metric: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// Statistical evidence must use at least this confidence level.
    #[serde(default)]
    pub min_confidence: Option<f64>,
    #[serde(default)]
    pub min_n: Option<usize>,
    #[serde(default)]
    pub min_trials: Option<usize>,
    /// Judgment evidence from an LLM judge needs at least this agreement
    /// (Cohen's kappa) with human labels.
    #[serde(default)]
    pub min_agreement: Option<f64>,
    /// Minimum software evidence level (`traced`, `tested`, `confirmed`).
    #[serde(default)]
    pub min_level: Option<EvidenceLevel>,
}

/// Paths a change under evaluation may not modify without separate approval.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protect {
    #[serde(default)]
    pub paths: Vec<String>,
    /// Accept pre-v0.23 approvals, which bind path names but not content,
    /// approver or expiry. Off by default.
    #[serde(default)]
    pub accept_v1_approvals: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub policy: PolicyMeta,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub protect: Protect,
}

/// A policy plus the digest of the exact bytes it was parsed from.
#[derive(Debug, Clone)]
pub struct LoadedPolicy {
    pub policy: Policy,
    pub digest: String,
    pub path: String,
}

impl Policy {
    pub fn parse(text: &str) -> Result<Self> {
        let p: Policy = toml::from_str(text).context("Invalid release policy")?;
        p.validate()?;
        Ok(p)
    }

    pub fn load(path: &Path) -> Result<LoadedPolicy> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read policy {}", path.display()))?;
        let text = String::from_utf8(bytes.clone())
            .with_context(|| format!("Policy {} is not UTF-8", path.display()))?;
        let policy = Self::parse(&text)
            .with_context(|| format!("Failed to load policy {}", path.display()))?;
        Ok(LoadedPolicy {
            policy,
            digest: format!("sha256:{}", super::evidence::sha256_hex(&bytes)),
            path: path.display().to_string(),
        })
    }

    fn validate(&self) -> Result<()> {
        if self.policy.name.trim().is_empty() {
            anyhow::bail!("[policy].name must not be empty");
        }
        let mut seen = std::collections::BTreeSet::new();
        for r in &self.rules {
            if !seen.insert(r.id.as_str()) {
                anyhow::bail!("duplicate rule id `{}`", r.id);
            }
            Glob::new(&r.checks)
                .with_context(|| format!("rule `{}`: invalid checks glob", r.id))?;
            if (r.min.is_some() || r.max.is_some()) && r.metric.is_none() {
                anyhow::bail!("rule `{}`: `min`/`max` need a `metric`", r.id);
            }
            if r.metric.is_some() && r.min.is_none() && r.max.is_none() {
                anyhow::bail!(
                    "rule `{}`: `metric` without `min` or `max` compares nothing; add a bound or drop the metric",
                    r.id
                );
            }
            for (name, v) in [
                ("min", r.min),
                ("max", r.max),
                ("min_agreement", r.min_agreement),
            ] {
                if let Some(v) = v
                    && !v.is_finite()
                {
                    anyhow::bail!("rule `{}`: `{name}` must be a finite number, not {v}", r.id);
                }
            }
            if let Some(c) = r.min_confidence
                && !(c > 0.0 && c < 1.0)
            {
                anyhow::bail!("rule `{}`: min_confidence must be in (0, 1)", r.id);
            }
        }
        if self.rules.is_empty() && !self.policy.require_all_checks_pass {
            anyhow::bail!(
                "policy `{}` has no rules and does not set require_all_checks_pass; it would accept anything",
                self.policy.name
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleOutcome {
    Satisfied,
    Violated,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleResult {
    pub rule: String,
    pub outcome: RuleOutcome,
    pub matched_checks: Vec<String>,
    pub reasons: Vec<String>,
}

/// Evaluates every rule of `policy` against the checks of `reports`.
pub fn evaluate(policy: &Policy, reports: &[AcceptanceReport]) -> Vec<RuleResult> {
    let mut results = Vec::new();

    if !policy.policy.subjects.is_empty() {
        let bad: Vec<String> = reports
            .iter()
            .filter(|r| !policy.policy.subjects.contains(&r.subject.kind))
            .map(|r| format!("{} ({})", r.subject.name, r.subject.kind.label()))
            .collect();
        results.push(RuleResult {
            rule: "policy.subjects".into(),
            outcome: if bad.is_empty() {
                RuleOutcome::Satisfied
            } else {
                RuleOutcome::Violated
            },
            matched_checks: vec![],
            reasons: bad
                .into_iter()
                .map(|s| format!("subject {s} is not covered by this policy"))
                .collect(),
        });
    }

    for rule in &policy.rules {
        results.push(evaluate_rule(rule, reports));
    }

    if policy.policy.require_all_checks_pass {
        let mut r = RuleResult {
            rule: "policy.require_all_checks_pass".into(),
            outcome: RuleOutcome::Satisfied,
            matched_checks: vec![],
            reasons: vec![],
        };
        for rep in reports {
            for c in &rep.checks {
                r.matched_checks.push(c.id.clone());
                match c.verdict {
                    CheckVerdict::Fail => {
                        r.outcome = RuleOutcome::Violated;
                        r.reasons.push(format!("{} failed", c.id));
                    }
                    CheckVerdict::Inconclusive if r.outcome != RuleOutcome::Violated => {
                        r.outcome = RuleOutcome::Unresolved;
                        r.reasons.push(format!("{} is inconclusive", c.id));
                    }
                    _ => {}
                }
            }
        }
        if r.matched_checks.is_empty() {
            r.outcome = RuleOutcome::Unresolved;
            r.reasons.push("no checks in the supplied reports".into());
        }
        results.push(r);
    }
    results
}

fn evaluate_rule(rule: &Rule, reports: &[AcceptanceReport]) -> RuleResult {
    let matcher: GlobMatcher = Glob::new(&rule.checks)
        .map(|g| g.compile_matcher())
        .unwrap_or_else(|_| Glob::new("").unwrap().compile_matcher());
    let mut matched: Vec<&Check> = Vec::new();
    for rep in reports {
        if let Some(kind) = rule.subject
            && rep.subject.kind != kind
        {
            continue;
        }
        matched.extend(rep.checks.iter().filter(|c| matcher.is_match(&c.id)));
    }

    let mut violated = Vec::new();
    let mut unresolved = Vec::new();
    if matched.len() < rule.min_checks {
        unresolved.push(format!(
            "expected at least {} check(s) matching `{}`, found {}",
            rule.min_checks,
            rule.checks,
            matched.len()
        ));
    }
    for check in &matched {
        match evaluate_check(rule, check) {
            (RuleOutcome::Violated, why) => violated.push(format!("{}: {why}", check.id)),
            (RuleOutcome::Unresolved, why) => unresolved.push(format!("{}: {why}", check.id)),
            (RuleOutcome::Satisfied, _) => {}
        }
    }
    let outcome = if !violated.is_empty() {
        RuleOutcome::Violated
    } else if !unresolved.is_empty() {
        RuleOutcome::Unresolved
    } else {
        RuleOutcome::Satisfied
    };
    let mut reasons = violated;
    reasons.extend(unresolved);
    RuleResult {
        rule: rule.id.clone(),
        outcome,
        matched_checks: matched.iter().map(|c| c.id.clone()).collect(),
        reasons,
    }
}

fn evaluate_check(rule: &Rule, check: &Check) -> (RuleOutcome, String) {
    use RuleOutcome::*;
    if !rule.kinds.is_empty() && !rule.kinds.contains(&check.kind) {
        return (
            Unresolved,
            format!(
                "{} evidence is not accepted by this rule (accepts: {})",
                check.kind.label(),
                rule.kinds
                    .iter()
                    .map(|k| k.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }

    if check.kind == EvidenceKind::Judgment {
        let rater = check.attributes.get("rater").map(String::as_str);
        if rater != Some("human") {
            let kappa = check.measurements.get("agreement_kappa").copied();
            match (rule.min_agreement, kappa) {
                (None, _) => {
                    return (
                        Unresolved,
                        "judgment from a non-human rater needs `min_agreement` in the rule".into(),
                    );
                }
                (Some(_), None) => {
                    return (
                        Unresolved,
                        "judge has no recorded agreement with human labels".into(),
                    );
                }
                (Some(min), Some(k)) if k < min => {
                    return (
                        Unresolved,
                        format!("judge agreement κ={k:.3} is below the required {min}"),
                    );
                }
                _ => {}
            }
            // κ is only as good as the calibration set behind it.
            let n_cal = check.measurements.get("n_calibration").copied();
            // The policy sets the floor (`min_n`, default 30), not the
            // report: `eval judge --min-calibration-n 1` must not lower it.
            let min_cal = rule.min_n.unwrap_or(30) as f64;
            match n_cal {
                None => {
                    return (
                        Unresolved,
                        "judge agreement has no recorded calibration size".into(),
                    );
                }
                Some(n) if n < min_cal => {
                    return (
                        Unresolved,
                        format!(
                            "judge agreement rests on {n} calibration item(s), below {min_cal}"
                        ),
                    );
                }
                _ => {}
            }
        }
    }

    if let Some(min_level) = rule.min_level {
        let level = check
            .attributes
            .get("evidence_level")
            .and_then(|s| serde_json::from_value::<EvidenceLevel>(s.clone().into()).ok())
            .unwrap_or_default();
        if level < min_level {
            return (
                Unresolved,
                format!(
                    "evidence level `{}` is below the required `{}`",
                    level.label(),
                    min_level.label()
                ),
            );
        }
    }

    // A check's own verdict always counts: an inconclusive check cannot
    // satisfy a threshold (its measurements may be partial), and a failed
    // check cannot be rescued by one.
    if rule.metric.is_some() {
        match check.verdict {
            CheckVerdict::Fail => return (Violated, first_reason(check, "check failed")),
            CheckVerdict::Inconclusive => {
                return (
                    Unresolved,
                    first_reason(
                        check,
                        "check is inconclusive; its measurements may be partial",
                    ),
                );
            }
            CheckVerdict::Pass | CheckVerdict::Info => {}
        }
    }

    let Some(metric) = rule.metric.as_deref() else {
        return match check.verdict {
            CheckVerdict::Pass => (Satisfied, String::new()),
            CheckVerdict::Fail => (Violated, first_reason(check, "check failed")),
            CheckVerdict::Inconclusive => {
                (Unresolved, first_reason(check, "check is inconclusive"))
            }
            CheckVerdict::Info => (
                Unresolved,
                "check only records measurements; give the rule a `metric`".into(),
            ),
        };
    };

    if let Some(est) = check.estimate.as_ref().filter(|e| e.metric == metric) {
        let defects = est.defects();
        if !defects.is_empty() {
            return (
                Unresolved,
                format!("unusable estimate: {}", defects.join("; ")),
            );
        }
        if let Some(c) = rule.min_confidence
            && est.confidence + 1e-12 < c
        {
            return (
                Unresolved,
                format!(
                    "interval confidence {} is below the required {c}",
                    est.confidence
                ),
            );
        }
        if let Some(n) = rule.min_n
            && est.n < n
        {
            return (Unresolved, format!("n={} is below the required {n}", est.n));
        }
        if let Some(t) = rule.min_trials
            && est.trials < t
        {
            return (
                Unresolved,
                format!("{} trial(s) is below the required {t}", est.trials),
            );
        }
        let ci = format!(
            "{metric}={:.4} [{:.4}, {:.4}] at {:.0}%, n={}",
            est.value,
            est.lower,
            est.upper,
            est.confidence * 100.0,
            est.n
        );
        if let Some(min) = rule.min {
            if est.upper < min {
                return (Violated, format!("{ci}: whole interval is below {min}"));
            }
            if est.lower < min {
                return (
                    Unresolved,
                    format!("{ci}: interval straddles the threshold {min}"),
                );
            }
        }
        if let Some(max) = rule.max {
            if est.lower > max {
                return (Violated, format!("{ci}: whole interval is above {max}"));
            }
            if est.upper > max {
                return (
                    Unresolved,
                    format!("{ci}: interval straddles the threshold {max}"),
                );
            }
        }
        return (Satisfied, ci);
    }

    let Some(&value) = check.measurements.get(metric) else {
        return (Unresolved, format!("no `{metric}` measurement or estimate"));
    };
    if check.kind == EvidenceKind::Statistical {
        return (
            Unresolved,
            format!("statistical `{metric}` has no confidence interval"),
        );
    }
    if let Some(min) = rule.min
        && value < min
    {
        return (Violated, format!("{metric}={value} is below {min}"));
    }
    if let Some(max) = rule.max
        && value > max
    {
        return (Violated, format!("{metric}={value} is above {max}"));
    }
    (Satisfied, format!("{metric}={value}"))
}

fn first_reason(check: &Check, fallback: &str) -> String {
    check
        .reasons
        .first()
        .cloned()
        .unwrap_or_else(|| fallback.to_string())
}
