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
use super::limits::Limit;
use crate::model::EvidenceLevel;
use anyhow::{Context, Result, bail};
use globset::{Glob, GlobMatcher};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum OnInconclusive {
    /// Hand the decision to a person (exit 3).
    #[default]
    Escalate,
    /// Treat unresolved evidence as a block (exit 1).
    Block,
}

/// How the statistical checks of one decision are corrected for being
/// many: without a correction, the chance that some null check passes by
/// luck grows with the number of checks.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Multiplicity {
    /// Each check is judged at its own interval's level.
    #[default]
    None,
    /// Holm's step-down procedure: the family-wise error rate (the chance
    /// that any null check passes) stays at or below `family_alpha`.
    Holm,
    /// Benjamini–Yekutieli: the false discovery rate stays at or below
    /// `family_alpha` under any dependence between checks. Weaker than
    /// Holm: some null checks may pass.
    By,
}

impl Multiplicity {
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Holm => "holm",
            Self::By => "by",
        }
    }
}

/// The newest policy format version this release reads. Version 2
/// (1.0.0-rc.3) adds `strict`; a version 1 policy means what it always did.
pub const POLICY_SCHEMA_VERSION: &str = "2";
/// Every policy format version this release reads.
pub const POLICY_SCHEMA_VERSIONS: [&str; 2] = ["1", POLICY_SCHEMA_VERSION];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolicyMeta {
    /// The policy format's version (0.35): 1 or 2, and 2 when `strict` is
    /// set. Absent means 1; any other major version is refused by name
    /// rather than read with a guessed meaning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<String>,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    /// Monotonic release number of a policy layer (v0.33). The gate refuses
    /// a layer older than `--min-layer-version` or than the highest serial
    /// its transparency log has recorded for that layer, so an old signed
    /// layer cannot be replayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<u64>,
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
    /// Strict acceptance (1.0.0-rc.3, format version 2). What is otherwise
    /// a warning blocks: a policy digest that was not pinned, changed paths
    /// that were not supplied, and evidence not signed by the evidence key.
    /// Version 1 approvals are refused, and a report about code that cannot
    /// be compared with the gated commit is unresolved. `gate --strict` asks
    /// for the same; neither can switch the other off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict: bool,
    /// Correction across every statistical threshold comparison in one
    /// decision (`none`, `holm` or `by`).
    #[serde(default)]
    pub multiplicity: Multiplicity,
    /// Family error rate for `multiplicity` (default 0.05).
    #[serde(default)]
    pub family_alpha: Option<f64>,
    /// In a merged policy where a base layer set both `multiplicity` and
    /// `require_all_checks_pass`: that layer's rules, the only ones that can
    /// stand in for the correction of a check judged by its own verdict. A
    /// lower layer's rule with a bound that always holds would otherwise
    /// switch the base's correction off. `None`: every rule counts.
    #[serde(skip)]
    pub correcting_rules: Option<std::collections::BTreeSet<String>>,
    /// The same for a rule without a `metric` of such a layer, by its id.
    #[serde(skip)]
    pub correcting_for: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
}

/// The major version of a dotted number (`2`, `2.1`); `None` for anything
/// else.
fn major_version(v: &str) -> Option<&str> {
    let v = v.trim();
    let numeric = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    v.split('.')
        .all(numeric)
        .then(|| v.split('.').next())
        .flatten()
}

fn default_version() -> String {
    "1".into()
}

fn one() -> usize {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
    // This, `min_n` and `min_trials` hold with or without a `metric`, and a
    // check that does not record the quantity is unresolved. (Not in the doc
    // comment: the text is part of the frozen policy schema.)
    #[serde(default)]
    pub min_confidence: Option<f64>,
    // At least this many items behind the check; for an LLM judge, in its
    // calibration set.
    #[serde(default)]
    pub min_n: Option<usize>,
    // At least this many repeated trials.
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
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Protect {
    #[serde(default)]
    pub paths: Vec<String>,
    /// Accept pre-v0.23 approvals, which bind path names but not content,
    /// approver or expiry. Off by default.
    #[serde(default)]
    pub accept_v1_approvals: bool,
    /// Each path as the policy states it, with those of `paths` that stand
    /// for it.
    #[serde(skip)]
    #[schemars(skip)]
    pub stated: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub policy: PolicyMeta,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub protect: Protect,
}

/// Puts `[protect].paths` in the form the gate matches changed paths in
/// (repository-relative, `/`-separated, no leading `./`), so a pattern
/// cannot silently match nothing (v1.0.0-rc.1):
///
/// - `\\` is a path separator, and leading `/`, `.` and empty segments are
///   dropped: `./golden/**`, `/golden/**`, `golden/./**` and `golden\\**`
///   mean `golden/**`; `..` is refused (1.0.0-rc.1 review);
/// - a pattern ending in `/`, or with no glob metacharacter, names a
///   directory as well as a file: `golden`, `golden/` also match
///   `golden/**`, while `golden` still matches a file of that name;
/// - a pattern that is empty after stripping (`/`, `./`) protects
///   everything;
/// - a `\\` before a glob metacharacter may also have been meant to escape it,
///   and a space at either end may be part of the name: both readings are
///   kept (1.0.0-rc.6 audit). So is, when a path is matched, the one of
///   brackets as characters ([`protect_readings`]).
///
/// Invalid globs are an error, unless they are names with brackets in them.
fn normalise_protect_path(raw: &str) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |p: String| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    let trimmed = raw.trim();
    let mut readings = vec![trimmed.to_string()];
    if !trimmed.is_empty() && trimmed != raw {
        readings.push(raw.to_string());
    }
    let escaped = unescape(trimmed);
    if escaped != trimmed {
        readings.push(escaped);
    }
    for raw in &readings {
        // A backslash is a path separator here (Windows spelling); `.` and
        // empty segments are dropped; `..` cannot name anything inside the
        // project and is refused (1.0.0-rc.1 review).
        let slashed = raw.replace('\\', "/");
        let dir_like = slashed.ends_with('/') || slashed.ends_with("/.");
        let mut segs: Vec<&str> = Vec::new();
        for seg in slashed.split('/') {
            match seg {
                "" | "." => {}
                ".." => bail!(
                    "[protect] path `{raw}` uses `..`; protect paths are relative to the project root and cannot leave it"
                ),
                s => segs.push(s),
            }
        }
        let joined = segs.join("/");
        let p = joined.as_str();
        if p.is_empty() {
            push("**".into());
            continue;
        }
        let literal = !p.contains(['*', '?', '[', ']', '{', '}']);
        if dir_like {
            push(format!("{p}/**"));
        } else if literal {
            push(p.to_string());
            push(format!("{p}/**"));
        } else {
            push(p.to_string());
        }
    }
    for p in &out {
        protect_readings(p)?;
    }
    Ok(out)
}

/// `path` with each metacharacter that has a `\\` before it in brackets,
/// which is how the glob syntax here escapes one.
fn unescape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.next_if(|n| c == '\\' && matches!(n, '[' | ']' | '{' | '}' | '*' | '?')) {
            Some(n) => out.extend(['[', n, ']']),
            None => out.push(c),
        }
    }
    out
}

/// The globs that a pattern of `[protect].paths` stands for: itself, and
/// with brackets or braces in it, also the path that is spelled that way and
/// what lies under it. `app/api/[id]/route.ts` is the name of a file, and as
/// a glob it matches everything but that file (1.0.0-rc.6 audit).
///
/// A pattern that is no valid glob is an error, unless its brackets come in
/// pairs: `app/[user-id]/page.tsx` is a name, `app/[id` a mistake.
pub fn protect_readings(pattern: &str) -> Result<Vec<String>> {
    let paired = |open: char, close: char| {
        let mut depth = 0i64;
        for c in pattern.chars() {
            depth += i64::from(c == open) - i64::from(c == close);
            if depth < 0 {
                return false;
            }
        }
        depth == 0
    };
    let mut out = Vec::new();
    let literal = crate::matcher::literal_brackets(pattern);
    // No glob, but a name whose brackets come in pairs: only its literal
    // reading below stands for it.
    let is_name = literal.is_some() && paired('[', ']') && paired('{', '}');
    let glob = Glob::new(pattern);
    if glob.is_ok() {
        out.push(pattern.to_string());
    } else if !is_name {
        glob.with_context(|| format!("invalid [protect] path pattern `{pattern}`"))?;
    }
    if let Some(literal) = literal {
        if !pattern.contains(['*', '?']) {
            out.push(format!("{literal}/**"));
        }
        out.push(literal);
    }
    Ok(out)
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
        let mut p: Policy = toml::from_str(text).context("Invalid release policy")?;
        p.validate()?;
        let mut paths: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw in std::mem::take(&mut p.protect.paths) {
            let forms = normalise_protect_path(&raw)?;
            let new = forms.iter().filter(|f| seen.insert((*f).clone()));
            paths.extend(new.cloned());
            p.protect.stated.push((raw, forms));
        }
        p.protect.paths = paths;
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
        if let Some(v) = &self.policy.schema_version
            && !major_version(v).is_some_and(|m| POLICY_SCHEMA_VERSIONS.contains(&m))
        {
            anyhow::bail!(
                "[policy].schema_version {v:?} is not supported: this CodeProof reads policy schema versions {}",
                POLICY_SCHEMA_VERSIONS.join(" and ")
            );
        }
        let stated = self.policy.schema_version.as_deref();
        if self.policy.strict && stated.and_then(major_version) != Some(POLICY_SCHEMA_VERSION) {
            anyhow::bail!(
                "[policy].strict needs `schema_version = \"2\"`, so that a CodeProof too old to know the setting refuses the policy"
            );
        }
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
            for (name, v, limit) in [
                ("min", r.min, Limit::Bound),
                ("max", r.max, Limit::Bound),
                ("min_agreement", r.min_agreement, Limit::Agreement),
                ("min_confidence", r.min_confidence, Limit::Confidence),
            ] {
                if let Some(Err(why)) = v.map(|v| limit.check(v)) {
                    anyhow::bail!("rule `{}`: `{name}`: {why}", r.id);
                }
            }
        }
        if let Some(a) = self.policy.family_alpha {
            if Limit::Confidence.check(a).is_err() {
                anyhow::bail!("[policy].family_alpha must be in (0, 1), not {a}");
            }
            if self.policy.multiplicity == Multiplicity::None {
                anyhow::bail!(
                    "[policy].family_alpha has no effect without `multiplicity = \"holm\"` or `\"by\"`"
                );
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RuleOutcome {
    Satisfied,
    Violated,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RuleResult {
    pub rule: String,
    pub outcome: RuleOutcome,
    pub matched_checks: Vec<String>,
    pub reasons: Vec<String>,
    /// The multiplicity correction applied to this rule's statistical
    /// comparisons, one entry per check and bound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adjustments: Vec<Adjustment>,
}

/// One statistical comparison after the decision-wide correction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Adjustment {
    pub check: String,
    pub metric: String,
    /// The bound tested, e.g. `>= 0.9`.
    pub bound: String,
    /// One-sided p-value of "the bound does not hold".
    pub p_value: f64,
    /// `exact-binomial` (from the successes and n of a single-trial
    /// proportion) or `interval-bound` (the bound `(1 − confidence) / 2`
    /// implied by an interval that excludes the threshold; 1 otherwise).
    pub p_method: String,
    /// The level this p-value had to meet: `holm` or `by`.
    pub procedure: String,
    pub adjusted_alpha: f64,
    /// Number of statistical comparisons in the family.
    pub family_size: usize,
    pub rejected: bool,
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
            adjustments: vec![],
            reasons: bad
                .into_iter()
                .map(|s| format!("subject {s} is not covered by this policy"))
                .collect(),
        });
    }

    let mut details: Vec<Vec<CheckOutcome>> = Vec::new();
    let repeated = repeated_reports(reports);
    for rule in &policy.rules {
        let (r, d) = evaluate_rule(rule, reports, &repeated);
        results.push(r);
        details.push(d);
    }
    if policy.policy.multiplicity != Multiplicity::None {
        let first = results.len() - details.len();
        correct_for_multiplicity(
            policy.policy.multiplicity,
            policy.policy.family_alpha.unwrap_or(0.05),
            &policy.rules,
            &mut results[first..],
            &mut details,
        );
    }

    let correction = Correction::new(policy, &results);
    // After the correction above, which decides the rules with a metric anew.
    let first = results.len() - policy.rules.len();
    let uncorrected: Vec<Vec<String>> = policy
        .rules
        .iter()
        .zip(&results[first..])
        .map(|(rule, r)| correction.missing_for(rule, r, reports))
        .collect();
    drop(correction);
    for (r, missing) in results[first..].iter_mut().zip(uncorrected) {
        if missing.is_empty() {
            continue;
        }
        if r.outcome != RuleOutcome::Violated {
            r.outcome = RuleOutcome::Unresolved;
        }
        r.reasons.push(format!(
            "multiplicity = \"{}\" cannot correct statistical checks judged by their own verdict ({}); give this rule a `metric` and a bound, or add a rule with them for these checks, in the layer that asks for the correction",
            policy.policy.multiplicity.label(),
            missing.join(", ")
        ));
    }

    if policy.policy.require_all_checks_pass {
        let correction = Correction::new(policy, &results);
        let only = policy.policy.correcting_rules.as_ref();
        let mut r = RuleResult {
            rule: "policy.require_all_checks_pass".into(),
            outcome: RuleOutcome::Satisfied,
            matched_checks: vec![],
            reasons: vec![],
            adjustments: vec![],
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
                    CheckVerdict::Pass
                        if policy.policy.multiplicity != Multiplicity::None
                            && c.kind == EvidenceKind::Statistical
                            && !correction.covers(rep, &c.id, only) =>
                    {
                        if r.outcome != RuleOutcome::Violated {
                            r.outcome = RuleOutcome::Unresolved;
                        }
                        r.reasons.push(format!(
                            "multiplicity = \"{}\" cannot correct {}, a statistical check judged by its own verdict; add a rule with a `metric` and a bound for it, in the layer that asks for the correction",
                            policy.policy.multiplicity.label(),
                            c.id
                        ));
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

/// Which statistical checks the correction for `multiplicity` reached.
///
/// The rule: under `multiplicity`, a statistical check counts as passed only
/// if a rule with a `metric` and a bound judged it, since only such a
/// comparison has a p-value to correct. What passes a check on its own
/// verdict (a rule without a metric, `require_all_checks_pass`) lets it
/// through at its own level, so it holds only for checks that such a rule
/// judged as well. A rule limited to one kind of subject judged only the
/// reports about that kind, and what one layer asks for, the rules of a
/// lower layer cannot give.
struct Correction<'a> {
    on: bool,
    for_rule: &'a std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// The rules with a metric, and the checks they matched.
    rules: Vec<(&'a Rule, std::collections::HashSet<&'a str>)>,
}

impl<'a> Correction<'a> {
    fn new(policy: &'a Policy, results: &'a [RuleResult]) -> Self {
        let on = policy.policy.multiplicity != Multiplicity::None;
        let first = results.len() - policy.rules.len();
        let rules = policy.rules.iter().zip(&results[first..]);
        Self {
            on,
            for_rule: &policy.policy.correcting_for,
            rules: rules
                .filter(|(rule, _)| on && rule.metric.is_some())
                .map(|(rule, r)| (rule, r.matched_checks.iter().map(String::as_str).collect()))
                .collect(),
        }
    }

    /// Whether one of the rules `only` (any, for `None`) judged the check.
    fn covers(
        &self,
        rep: &AcceptanceReport,
        id: &str,
        only: Option<&std::collections::BTreeSet<String>>,
    ) -> bool {
        self.rules.iter().any(|(rule, matched)| {
            only.is_none_or(|ids| ids.contains(&rule.id))
                && rule.subject.is_none_or(|k| k == rep.subject.kind)
                && matched.contains(id)
        })
    }

    /// The statistical checks that `rule` passed on their own verdict and
    /// that nothing corrected.
    fn missing_for(
        &self,
        rule: &Rule,
        result: &RuleResult,
        reports: &[AcceptanceReport],
    ) -> Vec<String> {
        if !self.on || rule.metric.is_some() {
            return vec![];
        }
        let matched: std::collections::HashSet<&str> =
            result.matched_checks.iter().map(String::as_str).collect();
        let only = self.for_rule.get(&rule.id);
        let mut out: Vec<String> = Vec::new();
        for rep in reports {
            if rule.subject.is_some_and(|k| k != rep.subject.kind) {
                continue;
            }
            for c in &rep.checks {
                if c.kind == EvidenceKind::Statistical
                    && c.verdict == CheckVerdict::Pass
                    && matched.contains(c.id.as_str())
                    && !self.covers(rep, &c.id, only)
                {
                    out.push(c.id.clone());
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Below this, an interval says little: at 50% every second one misses the
/// true value, at 0.01% nearly all do. 0.80 and 0.90 are in use.
pub const LOW_CONFIDENCE: f64 = 0.80;

/// What a gate says of the confidence levels its evidence was made with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfidenceLevels {
    /// How many intervals each level has, lowest level first.
    pub levels: Vec<(f64, usize)>,
    /// Why the evidence is weak: the check's interval is narrow because its
    /// level is below [`LOW_CONFIDENCE`], and a rule that decides on it sets
    /// no `min_confidence`. One that does has said what it accepts, whatever
    /// that is.
    pub low: Vec<String>,
}

/// A percentage without the noise of its multiplication.
#[doc(hidden)]
pub fn percent(share: f64) -> f64 {
    (share * 1e8).round() / 1e6
}

/// The confidence levels of the intervals that `policy` decides on.
pub fn confidence_levels(policy: &Policy, reports: &[AcceptanceReport]) -> ConfidenceLevels {
    let rules: Vec<(&Rule, GlobMatcher)> = policy
        .rules
        .iter()
        .filter_map(|r| Some((r, Glob::new(&r.checks).ok()?.compile_matcher())))
        .collect();
    let mut out = ConfidenceLevels::default();
    // By their bits: positive numbers are in the same order.
    let mut levels: std::collections::BTreeMap<u64, usize> = Default::default();
    for rep in reports {
        for c in &rep.checks {
            let Some(est) = &c.estimate else { continue };
            let about = rules.iter().filter(|(r, glob)| {
                r.subject.is_none_or(|k| k == rep.subject.kind)
                    && r.metric.as_ref().is_none_or(|m| *m == est.metric)
                    && (r.checks == c.id || glob.is_match(&c.id))
            });
            let (stated, silent): (Vec<&Rule>, Vec<&Rule>) = about
                .map(|(r, _)| *r)
                .partition(|r| r.min_confidence.is_some());
            let asked = policy.policy.require_all_checks_pass;
            if !asked && stated.is_empty() && silent.is_empty() {
                continue;
            }
            *levels.entry(est.confidence.to_bits()).or_default() += 1;
            if est.confidence + 1e-12 >= LOW_CONFIDENCE {
                continue;
            }
            let who = match silent.first() {
                Some(r) => format!("rule `{}` sets", r.id),
                None if asked && stated.is_empty() => "no rule about it sets".into(),
                None => continue,
            };
            let not = if silent.is_empty() { "" } else { "no " };
            out.low.push(format!(
                "{}: the interval of `{}` has a confidence of {}%, below {}%, and {who} {not}`min_confidence`: measure it at a higher level, or set the level that the policy accepts",
                c.id,
                est.metric,
                percent(est.confidence),
                percent(LOW_CONFIDENCE),
            ));
        }
    }
    let levels = levels
        .into_iter()
        .map(|(bits, n)| (f64::from_bits(bits), n));
    out.levels = levels.collect();
    out
}

impl ConfidenceLevels {
    /// One line for people, if there are intervals.
    pub fn line(&self) -> Option<String> {
        let one = |(level, n): &(f64, usize)| format!("{}% ({n})", percent(*level));
        let more = self.levels.len().saturating_sub(5);
        let mut all: Vec<String> = self.levels.iter().take(5).map(one).collect();
        if more > 0 {
            all.push(format!("{more} more"));
        }
        (!all.is_empty()).then(|| format!("confidence of the intervals: {}", all.join(", ")))
    }
}

/// Under strict acceptance a requirement counts from this level: its mapped
/// tests were seen to run.
pub(crate) const SEEN_TO_RUN: EvidenceLevel = EvidenceLevel::Tested;

/// The check with the verdict of a whole verification, which says of each of
/// its requirements that it is met.
pub(crate) const VERIFICATION: &str = "software.verification";

/// The requirements that a strict gate does not count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UnseenRequirements {
    /// Why the evidence is weak, one line for each rule that relies on it and
    /// sets no `min_level`. One that does has said what it accepts.
    pub relied_on: Vec<String>,
    /// What to say where nothing in the policy asks for them.
    pub not_asked: Vec<String>,
}

fn level_of(check: &Check) -> EvidenceLevel {
    check
        .attributes
        .get("evidence_level")
        .and_then(|s| serde_json::from_value::<EvidenceLevel>(s.clone().into()).ok())
        .unwrap_or_default()
}

/// The rule: a requirement of a verification report counts only if its mapped
/// tests were seen to run, or a contract of it was. An exit code of 0 says
/// nothing of a test that was not collected, and a mutant that was killed only
/// that some test failed: the report does not say which. Whoever accepts less
/// says so with `min_level`, as with `min_confidence` ([`confidence_levels`]).
///
/// The verdict of the verification rests on all of them, so a rule about that
/// one relies on each that no rule is about itself. The result of a suite says
/// nothing of requirements, and a policy that asks for that alone is told so.
pub(crate) fn unseen_requirements(
    policy: &Policy,
    reports: &[AcceptanceReport],
) -> UnseenRequirements {
    // By the cause: what is seen, and the way out.
    const NOT_SEEN: &str = "no result names the tests mapped to them";
    const LEFT_OUT: &str = "a mapped test is skipped, commented out, or declared in a way CodeProof does not read, and no result shows it passing";
    const LET_RUN: &str = "Let that test run, declare it with `test` or `it` itself, or take the requirement off it (the reasons of the check name it)";
    const WAY_OUT: &str = "Use a reporter that names each test (`pytest -v`, `python -m unittest -v -b`, `go test -v`, `cargo test`, `node --test --test-reporter=tap`, `ruby test_x.rb -v`) or a JUnit file in `[project] results`";
    const ACCEPT: &str = "accept it: leave the rules as they are, and add one about `requirement.*` that states `min_level = \"traced\"`";
    // What such a rule asks of other checks must not go with the level.
    const SPLIT: &str = "accept it with two rules in place of this one: this one without the requirements in its `checks`, and one that asks for the same of `requirement.*` and states `min_level = \"traced\"`";
    let rules: Vec<(&Rule, GlobMatcher)> = policy
        .rules
        .iter()
        .filter(|r| r.subject.is_none_or(|k| k == SubjectKind::Software))
        .filter_map(|r| Some((r, Glob::new(&r.checks).ok()?.compile_matcher())))
        .collect();
    // By the rule that relies on them, in the order they are found.
    let mut relied: Vec<((&str, String), Vec<&str>)> = Vec::new();
    let mut not_asked: Vec<((&str, &str), Vec<&str>)> = Vec::new();
    let software = |r: &&AcceptanceReport| r.subject.kind == SubjectKind::Software;
    for rep in reports.iter().filter(software) {
        let about = |id: &str| -> Vec<&Rule> {
            let about = rules
                .iter()
                .filter(|(r, glob)| r.checks == id || glob.is_match(id));
            about.map(|(r, _)| *r).collect()
        };
        // `verify` matches the two in any case of the letters.
        let by_contract: std::collections::HashSet<String> = rep
            .checks
            .iter()
            .filter_map(met_by_contract)
            .map(str::to_ascii_lowercase)
            .collect();
        let whole = about(VERIFICATION);
        for c in &rep.checks {
            let Some(id) = c.id.strip_prefix("requirement.") else {
                continue;
            };
            // What failed or is inconclusive does not count anyway, and what
            // is formal or statistical is no matter of tests.
            if !matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info)
                || !matches!(c.kind, EvidenceKind::Observed | EvidenceKind::Static)
                || level_of(c) >= SEEN_TO_RUN
                || by_contract.contains(&id.to_ascii_lowercase())
            {
                continue;
            }
            let (cause, way) = match crate::limitations::left_out_in_source(&c.reasons) {
                true => (LEFT_OUT, LET_RUN),
                false => (NOT_SEEN, WAY_OUT),
            };
            let own = about(&c.id);
            let who = match own.iter().find(|r| r.min_level.is_none()) {
                Some(r) => format!(
                    "rule `{}` sets no `min_level`. {way}, or {}",
                    r.id,
                    match r.checks.starts_with("requirement.") {
                        true => "accept it with `min_level = \"traced\"` in that rule",
                        false => SPLIT,
                    }
                ),
                None if !own.is_empty() => continue,
                None if policy.policy.require_all_checks_pass => {
                    format!(
                        "`require_all_checks_pass` asks for them, and no rule about them sets `min_level`. {way}, or {ACCEPT}"
                    )
                }
                None => match whole.first() {
                    Some(r) => format!(
                        "rule `{}` takes the verdict that rests on them, and no rule about them sets `min_level`. {way}, or {ACCEPT}",
                        r.id
                    ),
                    None => {
                        match not_asked.iter_mut().find(|(w, _)| *w == (cause, way)) {
                            Some((_, ids)) => ids.push(&c.id),
                            None => not_asked.push(((cause, way), vec![&c.id])),
                        }
                        continue;
                    }
                },
            };
            let who = (cause, who);
            match relied.iter_mut().find(|(w, _)| *w == who) {
                Some((_, ids)) => ids.push(&c.id),
                None => relied.push((who, vec![&c.id])),
            }
        }
    }
    let relied = relied.iter().map(|((cause, who), ids)| {
        format!(
            "{}: {cause} (their evidence level is below `{}`), and {who}",
            super::gate::few(ids),
            SEEN_TO_RUN.label()
        )
    });
    let not_asked = not_asked.iter().map(|((cause, way), ids)| {
        format!(
            "{}: {cause}, and no rule asks for these requirements: the decision says nothing of them. {way}, and have a rule ask for `requirement.*`",
            super::gate::few(ids)
        )
    });
    UnseenRequirements {
        relied_on: relied.collect(),
        not_asked: not_asked.collect(),
    }
}

/// The verifications that passed although no test ran, each with whether the
/// policy relies on it.
///
/// The rule: `software.verification` counts if a run of the tests, or of a
/// contract, is in the report. `verify --skip-tests` passes on the source
/// alone, and so did a project without a test command before 1.0.0-rc.14. A
/// rule that takes this has said so with `kinds = ["static"]`; one about
/// `static.findings` asks for no run in the first place.
pub(crate) fn without_a_run(policy: &Policy, reports: &[AcceptanceReport]) -> Vec<(bool, String)> {
    let software = |r: &&AcceptanceReport| r.subject.kind == SubjectKind::Software;
    let is_about = |r: &&Rule| {
        let of_software = r.subject.is_none_or(|k| k == SubjectKind::Software);
        of_software
            && Glob::new(&r.checks).is_ok_and(|g| g.compile_matcher().is_match(VERIFICATION))
    };
    let about: Vec<&Rule> = policy.rules.iter().filter(is_about).collect();
    let mut out = Vec::new();
    for rep in reports.iter().filter(software) {
        let mut all = rep.checks.iter();
        let Some(whole) = all.find(|c| {
            c.id == VERIFICATION && matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info)
        }) else {
            continue;
        };
        let has = |of: &dyn Fn(&Check) -> bool| rep.checks.iter().any(of);
        // Every report of `verify` has the findings, and only one with a run
        // has the suite. Those that an earlier release converted say
        // `observed` in any case.
        let ran = has(&|c| c.id == "tests.suite")
            || has(&|c| c.id.starts_with("contract.") && c.verdict != CheckVerdict::Inconclusive)
            || !has(&|c| c.id == "static.findings");
        let is_static = whole.kind == EvidenceKind::Static;
        if ran && !is_static {
            continue;
        }
        let takes = |r: &&Rule| r.kinds.contains(&EvidenceKind::Static);
        let who = match about.iter().find(|r| !takes(r)) {
            Some(r) => format!("rule `{}` relies on it", r.id),
            None if !about.is_empty() => continue,
            None if policy.policy.require_all_checks_pass => {
                "`require_all_checks_pass` relies on it".to_string()
            }
            None => "no rule asks for it".to_string(),
        };
        out.push((
            !who.starts_with("no rule"),
            format!(
                "`{VERIFICATION}` of {} passed, but no test was seen to run: the verdict is about the source alone, and {who}. Run `codeproof verify` with a `test_command` that runs the tests, or accept it in a rule about `{VERIFICATION}` with `kinds = [\"static\"]`",
                rep.subject.name
            ),
        ));
    }
    out
}

/// Whether the policy looks at a check of `report` whose id begins with
/// `prefix`.
pub(crate) fn asks_for(policy: &Policy, report: &AcceptanceReport, prefix: &str) -> bool {
    let of = |r: &&Rule| r.subject.is_none_or(|k| k == report.subject.kind);
    policy.policy.require_all_checks_pass
        || policy.rules.iter().filter(of).any(|r| {
            let glob = Glob::new(&r.checks).ok().map(|g| g.compile_matcher());
            let asked = |id: &str| r.checks == id || glob.as_ref().is_some_and(|g| g.is_match(id));
            let mut checks = report.checks.iter().filter(|c| c.id.starts_with(prefix));
            checks.any(|c| asked(&c.id))
        })
}

/// The requirement that `check` shows by a contract that held. The title is
/// all that a converted report has of it.
fn met_by_contract(check: &Check) -> Option<&str> {
    let name = check.id.strip_prefix("contract.")?;
    let id = check.title.strip_prefix("Contract ")?.strip_prefix(name)?;
    let held = check.verdict == CheckVerdict::Pass && check.kind == EvidenceKind::Observed;
    id.strip_prefix(" for ").filter(|_| held)
}

/// Calibration items a model judge needs when the rule sets no `min_n`.
pub const DEFAULT_MIN_CALIBRATION: usize = 30;

/// What one rule concluded about one matched check, kept so the
/// multiplicity correction can revisit it.
struct CheckOutcome {
    /// From a report that says the same as an earlier one.
    repeated: bool,
    check: String,
    outcome: RuleOutcome,
    why: String,
    hypotheses: Vec<Hypothesis>,
}

struct Hypothesis {
    metric: String,
    bound: String,
    p: f64,
    p_method: &'static str,
}

/// The one-sided p-values of `check`'s statistical comparisons under
/// `rule`, one per bound. Only checks whose estimate for the rule's metric
/// is usable take part; anything else is already unresolved.
fn hypotheses(rule: &Rule, check: &Check) -> Vec<Hypothesis> {
    let Some(metric) = rule.metric.as_deref() else {
        return vec![];
    };
    let Some(est) = check.estimate.as_ref().filter(|e| e.metric == metric) else {
        return vec![];
    };
    if !est.defects().is_empty() {
        return vec![];
    }
    let exact = matches!(est.method.as_str(), "wilson" | "clopper-pearson")
        && est.trials == 1
        && (0.0..=1.0).contains(&est.value);
    // The exact test counts items. A share that is none of whole ones counts
    // as the next one down for `min` and up for `max`: the nearest one made a
    // failure of some, and the interval alone is no test at every level
    // (review of 1.0.0-rc.10).
    // A count that the report states with it is no guess.
    let stated = check.measurements.get("successes");
    let stated = stated.and_then(|s| super::stats::stated_items(est.value, est.n, *s));
    let (at_least, at_most) =
        stated.map_or_else(|| super::stats::whole_items(est.value, est.n), |s| (s, s));
    let mut out = Vec::new();
    for (lower_side, bound) in [(true, rule.min), (false, rule.max)] {
        let Some(t) = bound else { continue };
        let (p, p_method) = if exact {
            let p = if lower_side {
                // H0: rate <= t. Evidence against it: many successes.
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else {
                    super::stats::binomial_upper_tail(at_least, est.n, t)
                }
            } else if t >= 1.0 {
                0.0
            } else if t <= 0.0 {
                1.0
            } else {
                super::stats::binomial_lower_tail(at_most, est.n, t)
            };
            (p, "exact-binomial")
        } else {
            let excludes = if lower_side {
                est.lower >= t
            } else {
                est.upper <= t
            };
            let p = if excludes {
                (1.0 - est.confidence) / 2.0
            } else {
                1.0
            };
            (p, "interval-bound")
        };
        out.push(Hypothesis {
            metric: metric.to_string(),
            bound: format!("{} {t}", if lower_side { ">=" } else { "<=" }),
            p,
            p_method,
        });
    }
    out
}

/// Applies Holm or Benjamini–Yekutieli across every statistical comparison
/// of the decision. A comparison that is not rejected turns its check from
/// satisfied into unresolved; a correction never turns anything into a
/// pass, and violations stand as they are.
fn correct_for_multiplicity(
    procedure: Multiplicity,
    alpha: f64,
    rules: &[Rule],
    results: &mut [RuleResult],
    details: &mut [Vec<CheckOutcome>],
) {
    // (1 − 0.95) / 2 is a hair above 0.025: that is no larger p-value. Beside
    // the rounding of the level there is that of the confidence, which is one
    // of 1 and not of the small difference to it; but it never makes up for
    // more than a thousandth of the level.
    let within = |h: &Hypothesis, level: f64| {
        let rounded = match h.p_method {
            "interval-bound" => (f64::EPSILON / 2.0).min(level * 1e-3),
            _ => 0.0,
        };
        h.p <= level * (1.0 + 1e-12) + rounded
    };
    // (rule index, check index, hypothesis index, p)
    let mut family: Vec<(usize, usize, usize, f64)> = Vec::new();
    for (ri, checks) in details.iter().enumerate() {
        for (ci, c) in checks.iter().enumerate() {
            for (hi, h) in c.hypotheses.iter().enumerate() {
                family.push((ri, ci, hi, h.p));
            }
        }
    }
    let m = family.len();
    if m == 0 {
        return;
    }
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| family[a].3.total_cmp(&family[b].3));
    let of = |i: usize| &details[family[i].0][family[i].1].hypotheses[family[i].2];
    let mut level = vec![0.0; m];
    let mut rejected = vec![false; m];
    match procedure {
        Multiplicity::None => return,
        Multiplicity::Holm => {
            let mut still = true;
            for (rank, &i) in order.iter().enumerate() {
                level[i] = alpha / (m - rank) as f64;
                still = still && within(of(i), level[i]);
                rejected[i] = still;
            }
        }
        Multiplicity::By => {
            let c_m: f64 = (1..=m).map(|i| 1.0 / i as f64).sum();
            let mut k = 0;
            for (rank, &i) in order.iter().enumerate() {
                level[i] = (rank + 1) as f64 * alpha / (m as f64 * c_m);
                if within(of(i), level[i]) {
                    k = rank + 1;
                }
            }
            for &i in order.iter().take(k) {
                rejected[i] = true;
            }
        }
    }
    for (fi, &(ri, ci, hi, p)) in family.iter().enumerate() {
        let c = &mut details[ri][ci];
        let h = &c.hypotheses[hi];
        results[ri].adjustments.push(Adjustment {
            check: c.check.clone(),
            metric: h.metric.clone(),
            bound: h.bound.clone(),
            p_value: p,
            p_method: h.p_method.to_string(),
            procedure: procedure.label().to_string(),
            adjusted_alpha: level[fi],
            family_size: m,
            rejected: rejected[fi],
        });
        if !rejected[fi] && c.outcome == RuleOutcome::Satisfied {
            c.outcome = RuleOutcome::Unresolved;
            c.why = format!(
                "{} {}: p={:.3e} ({}) is above the {}-adjusted level {:.3e} for {m} statistical comparison(s)",
                h.metric,
                h.bound,
                p,
                h.p_method,
                procedure.label(),
                level[fi]
            );
        }
    }
    for (ri, checks) in details.iter().enumerate() {
        let (outcome, reasons) = combine(checks, too_few(&rules[ri], checks));
        results[ri].outcome = outcome;
        results[ri].reasons = reasons;
    }
}

fn too_few(rule: &Rule, checks: &[CheckOutcome]) -> Option<String> {
    let again = checks.iter().filter(|c| c.repeated).count();
    let found = checks.len() - again;
    (found < rule.min_checks).then(|| {
        format!(
            "expected at least {} check(s) matching `{}`, found {}{}",
            rule.min_checks,
            rule.checks,
            found,
            if again > 0 {
                format!(" ({again} more in a report given twice)")
            } else {
                String::new()
            }
        )
    })
}

/// A rule's outcome from its checks: any violation wins, then anything
/// unresolved, and a rule with too few matched checks is unresolved.
fn combine(checks: &[CheckOutcome], too_few: Option<String>) -> (RuleOutcome, Vec<String>) {
    let mut violated = Vec::new();
    let mut unresolved: Vec<String> = too_few.into_iter().collect();
    for c in checks {
        match c.outcome {
            RuleOutcome::Violated => violated.push(format!("{}: {}", c.check, c.why)),
            RuleOutcome::Unresolved => unresolved.push(format!("{}: {}", c.check, c.why)),
            RuleOutcome::Satisfied => {}
        }
    }
    let outcome = if !violated.is_empty() {
        RuleOutcome::Violated
    } else if !unresolved.is_empty() {
        RuleOutcome::Unresolved
    } else {
        RuleOutcome::Satisfied
    };
    violated.extend(unresolved);
    (outcome, violated)
}

/// Which reports say the same as an earlier one, their seals and the files
/// they were read from aside: given twice, or as a copy, a report is still
/// one piece of evidence. Two runs of a tool are
/// told apart by the time they state.
fn repeated_reports(reports: &[AcceptanceReport]) -> Vec<bool> {
    let mut seen = std::collections::HashSet::new();
    reports
        .iter()
        .map(|r| {
            let mut bare = AcceptanceReport {
                seal: None,
                ..r.clone()
            };
            bare.sources.retain(|s| s.kind != "report");
            serde_json::to_vec(&bare).is_ok_and(|b| !seen.insert(super::evidence::sha256_hex(&b)))
        })
        .collect()
}

fn evaluate_rule(
    rule: &Rule,
    reports: &[AcceptanceReport],
    repeated: &[bool],
) -> (RuleResult, Vec<CheckOutcome>) {
    // A pattern without glob syntax matches exactly one id; comparing it as
    // a string gives the same answer without compiling a matcher per call.
    let literal = !rule.checks.contains(['*', '?', '[', ']', '{', '}', '\\']);
    let matcher: Option<GlobMatcher> = (!literal).then(|| {
        Glob::new(&rule.checks)
            .map(|g| g.compile_matcher())
            .unwrap_or_else(|_| Glob::new("").unwrap().compile_matcher())
    });
    let is_match = |id: &str| match &matcher {
        Some(m) => m.is_match(id),
        None => id == rule.checks,
    };
    let mut matched: Vec<(&Check, &bool)> = Vec::new();
    for (rep, repeated) in reports.iter().zip(repeated) {
        if let Some(kind) = rule.subject
            && rep.subject.kind != kind
        {
            continue;
        }
        matched.extend(
            rep.checks
                .iter()
                .filter(|c| is_match(&c.id))
                .map(|c| (c, repeated)),
        );
    }

    let details: Vec<CheckOutcome> = matched
        .iter()
        .map(|(check, repeated)| {
            let (outcome, why) = evaluate_check(rule, check);
            CheckOutcome {
                check: check.id.clone(),
                outcome,
                why,
                repeated: **repeated,
                hypotheses: hypotheses(rule, check),
            }
        })
        .collect();
    let (outcome, reasons) = combine(&details, too_few(rule, &details));
    (
        RuleResult {
            rule: rule.id.clone(),
            outcome,
            matched_checks: matched.iter().map(|(c, _)| c.id.clone()).collect(),
            reasons,
            adjustments: vec![],
        },
        details,
    )
}

/// Why the evidence behind `check` is smaller or weaker than the rule's
/// `min_n`, `min_trials` and `min_confidence`. They hold with or without a
/// `metric`: a check that does not record what is asked for has not been
/// shown to meet it.
fn below_minimum(rule: &Rule, check: &Check) -> Option<String> {
    let est = check.estimate.as_ref();
    let measured = |k: &str| check.measurements.get(k).copied();
    // Not a number is not enough either.
    let below = |have: f64, need: f64| have.is_nan() || have < need;
    let missing =
        |k: &str, what: &str| format!("the rule sets `{k}`, and the check does not record {what}");
    if let Some(c) = rule.min_confidence {
        match est.map(|e| e.confidence) {
            None => return Some(missing("min_confidence", "a confidence level")),
            Some(have) if below(have + 1e-12, c) => {
                return Some(format!(
                    "interval confidence {have} is below the required {c}"
                ));
            }
            Some(_) => {}
        }
    }
    // For a judge, `min_n` is the size of its calibration set, tested above.
    let judge = check.kind == EvidenceKind::Judgment
        && check.attributes.get("rater").map(String::as_str) != Some("human");
    if let Some(n) = rule.min_n.filter(|_| !judge || rule.metric.is_some()) {
        match est.map(|e| e.n as f64).or_else(|| measured("n")) {
            None if judge => {}
            None => return Some(missing("min_n", "a sample size (`n`)")),
            Some(have) if below(have, n as f64) => {
                return Some(format!("n={have} is below the required {n}"));
            }
            Some(_) => {}
        }
    }
    if let Some(t) = rule.min_trials {
        match measured("trials").or_else(|| est.map(|e| e.trials as f64)) {
            None => return Some(missing("min_trials", "how many trials it had")),
            Some(have) if below(have, t as f64) => {
                return Some(format!("{have} trial(s) is below the required {t}"));
            }
            Some(_) => {}
        }
    }
    None
}

/// Why a rule cannot use a figure of `check`: some of the items lack what it
/// is computed from. Those may be the slow and the expensive ones, so a
/// latency without them does not keep to a bound (1.0.0-rc.6 audit).
fn figures_of_some(rule: &Rule, check: &Check) -> Option<String> {
    let metric = rule.metric.as_deref()?;
    let (samples, missing) = (
        check.measurements.get("samples")?,
        check.measurements.get("missing")?,
    );
    let counts = ["n", "samples", "missing"].contains(&metric);
    // Not a number is not none.
    (!counts && *missing != 0.0).then(|| {
        format!("{missing} item(s) have no value, so `{metric}` is of the other {samples} only")
    })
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
            let min_cal = rule.min_n.unwrap_or(DEFAULT_MIN_CALIBRATION) as f64;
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
        let level = level_of(check);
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

    if let Some(why) = below_minimum(rule, check) {
        // A failed check stays a violation, however small its sample.
        return if check.verdict == CheckVerdict::Fail {
            (Violated, first_reason(check, "check failed"))
        } else {
            (Unresolved, why)
        };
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
    if let Some(why) = figures_of_some(rule, check) {
        return (Unresolved, why);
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
        let ci = format!(
            "{metric}={:.4} [{:.4}, {:.4}] at {}%, n={}",
            est.value,
            est.lower,
            est.upper,
            percent(est.confidence),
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
