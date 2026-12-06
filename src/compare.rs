use crate::model::{
    EvidenceStatus, Finding, FindingKind, RequirementStatus, RuntimeEvidenceStatus, Severity,
    VerificationReport,
};
use owo_colors::OwoColorize;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Structured delta between a baseline `VerificationReport` and a current `VerificationReport`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportDiff {
    pub baseline_project: String,
    pub current_project: String,
    pub trust_score_delta: i16,
    pub mutation_score_delta: Option<f64>,
    pub new_findings: Vec<Finding>,
    pub resolved_findings: Vec<Finding>,
    pub regressed_requirements: Vec<String>,
    pub improved_requirements: Vec<String>,
    #[serde(default)]
    pub invalidated_requirements: Vec<String>,
    pub has_regressions: bool,
}

fn finding_key(f: &Finding) -> (String, usize, String, String) {
    (
        f.file.clone(),
        f.line,
        f.kind.slug().to_string(),
        f.symbol.clone(),
    )
}

fn requirement_rank(status: RequirementStatus) -> u8 {
    match status {
        RequirementStatus::NotTested | RequirementStatus::Inconclusive => 0,
        RequirementStatus::Failed => 1,
        RequirementStatus::Weak => 2,
        RequirementStatus::Verified | RequirementStatus::NotApplicable => 3,
    }
}

/// Compares `baseline` and `current` verification reports and detects regressions.
pub fn compare_reports(baseline: &VerificationReport, current: &VerificationReport) -> ReportDiff {
    let trust_score_delta = current.trust_score as i16 - baseline.trust_score as i16;
    let mutation_score_delta = match (&baseline.mutation, &current.mutation) {
        (Some(b), Some(c)) => match (b.conclusive_score_pct, c.conclusive_score_pct) {
            (Some(bs), Some(cs)) => Some(((cs - bs) * 10.0).round() / 10.0),
            _ => None,
        },
        _ => None,
    };

    let base_keys: HashSet<_> = baseline.findings.iter().map(finding_key).collect();
    let curr_keys: HashSet<_> = current.findings.iter().map(finding_key).collect();

    let new_findings: Vec<Finding> = current
        .findings
        .iter()
        .filter(|f| !base_keys.contains(&finding_key(f)))
        .cloned()
        .collect();
    let resolved_findings: Vec<Finding> = baseline
        .findings
        .iter()
        .filter(|f| !curr_keys.contains(&finding_key(f)))
        .cloned()
        .collect();

    let base_reqs: HashMap<&str, RequirementStatus> = baseline
        .requirements
        .iter()
        .map(|r| (r.id.as_str(), r.status))
        .collect();

    let mut regressed_requirements = Vec::new();
    let mut improved_requirements = Vec::new();
    let mut invalidated_requirements = Vec::new();
    let source_changed = baseline.source_tree_hash != current.source_tree_hash;

    for req in &current.requirements {
        if let Some(&old_status) = base_reqs.get(req.id.as_str()) {
            let old_rank = requirement_rank(old_status);
            let new_rank = requirement_rank(req.status);
            if new_rank < old_rank {
                regressed_requirements.push(format!(
                    "{} ({} -> {})",
                    req.id,
                    old_status.label(),
                    req.status.label()
                ));
            } else if new_rank > old_rank {
                improved_requirements.push(format!(
                    "{} ({} -> {})",
                    req.id,
                    old_status.label(),
                    req.status.label()
                ));
            }

            let has_cp014 = current
                .findings
                .iter()
                .any(|f| f.kind == FindingKind::StaleRequirementEvidence && f.symbol == req.id);
            let stale_after_edit = source_changed
                && old_status == EvidenceStatus::Verified
                && (has_cp014
                    || (req.status != EvidenceStatus::Verified
                        && req.runtime_evidence != RuntimeEvidenceStatus::Passed));
            if stale_after_edit {
                invalidated_requirements.push(format!(
                    "{} (was Verified at source {}; now {})",
                    req.id,
                    &baseline.source_tree_hash[..baseline.source_tree_hash.len().min(12)],
                    req.status.label()
                ));
            }
        }
    }

    let has_new_blocker = new_findings
        .iter()
        .any(|f| matches!(f.severity, Severity::Critical | Severity::High));
    let mut_regressed = mutation_score_delta.is_some_and(|d| d < -0.5);

    let has_regressions = !regressed_requirements.is_empty()
        || !invalidated_requirements.is_empty()
        || has_new_blocker
        || trust_score_delta < 0
        || mut_regressed;

    ReportDiff {
        baseline_project: baseline.project_name.clone(),
        current_project: current.project_name.clone(),
        trust_score_delta,
        mutation_score_delta,
        new_findings,
        resolved_findings,
        regressed_requirements,
        improved_requirements,
        invalidated_requirements,
        has_regressions,
    }
}

/// Renders a terminal comparison summary.
pub fn render_diff_terminal(diff: &ReportDiff) -> String {
    let mut out = String::new();
    let status = if diff.has_regressions {
        "REGRESSION DETECTED".red().bold().to_string()
    } else {
        "NO REGRESSIONS".green().bold().to_string()
    };
    out.push_str(&format!(
        "{} ({} -> {}) — {}\n\n",
        "CodeProof Baseline Comparison".bold(),
        diff.baseline_project,
        diff.current_project,
        status
    ));
    out.push_str(&format!(
        "  Trust Score Delta    : {:+}\n",
        diff.trust_score_delta
    ));
    if let Some(m_delta) = diff.mutation_score_delta {
        out.push_str(&format!("  Mutation Score Delta : {:+.1}%\n", m_delta));
    }
    out.push_str(&format!(
        "  New Findings         : {}\n  Resolved Findings    : {}\n\n",
        diff.new_findings.len(),
        diff.resolved_findings.len()
    ));

    if !diff.regressed_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Regressed Requirements".red().bold()));
        for r in &diff.regressed_requirements {
            out.push_str(&format!("  ✗ {r}\n"));
        }
        out.push('\n');
    }

    if !diff.invalidated_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Invalidated Requirements".yellow().bold()));
        for r in &diff.invalidated_requirements {
            out.push_str(&format!("  ! {r}\n"));
        }
        out.push('\n');
    }

    if !diff.improved_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Improved Requirements".green().bold()));
        for r in &diff.improved_requirements {
            out.push_str(&format!("  ✓ {r}\n"));
        }
        out.push('\n');
    }

    if !diff.new_findings.is_empty() {
        out.push_str(&format!("{}\n", "New Integrity Findings".yellow().bold()));
        for f in &diff.new_findings {
            out.push_str(&format!(
                "  [{}] {}:{} — {}\n",
                f.severity.label(),
                f.file,
                f.line,
                f.message
            ));
        }
        out.push('\n');
    }

    out
}

/// Renders a Markdown comparison summary for Pull Requests.
pub fn render_diff_markdown(diff: &ReportDiff) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "## CodeProof Comparison (`{}` → `{}`) — {}\n\n",
        diff.baseline_project,
        diff.current_project,
        if diff.has_regressions {
            "REGRESSION"
        } else {
            "CLEAN"
        }
    ));
    out.push_str(&format!(
        "- **Trust Score Delta:** `{:+}`\n",
        diff.trust_score_delta
    ));
    if let Some(m) = diff.mutation_score_delta {
        out.push_str(&format!("- **Mutation Score Delta:** `{:+.1}%`\n", m));
    }
    out.push_str(&format!(
        "- **New Findings:** `{}` | **Resolved Findings:** `{}`\n\n",
        diff.new_findings.len(),
        diff.resolved_findings.len()
    ));
    if !diff.regressed_requirements.is_empty() {
        out.push_str("### Regressed Requirements\n");
        for r in &diff.regressed_requirements {
            out.push_str(&format!("- {r}\n"));
        }
        out.push('\n');
    }
    if !diff.invalidated_requirements.is_empty() {
        out.push_str("### Invalidated Requirements\n");
        for r in &diff.invalidated_requirements {
            out.push_str(&format!("- {r}\n"));
        }
        out.push('\n');
    }
    if !diff.improved_requirements.is_empty() {
        out.push_str("### Improved Requirements\n");
        for r in &diff.improved_requirements {
            out.push_str(&format!("- {r}\n"));
        }
        out.push('\n');
    }
    out
}
