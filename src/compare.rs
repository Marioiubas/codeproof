use crate::exec::redact_command;
use crate::model::{
    EvidenceStatus, Finding, FindingKind, RequirementStatus, RuntimeEvidenceStatus, Severity,
    VerificationReport,
};
use crate::run_outcome::gate_in;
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
    /// Requirements in the baseline that the current report no longer has
    /// (v0.23): deleting a requirement is a regression, not a clean diff.
    #[serde(default)]
    pub removed_requirements: Vec<String>,
    /// `PASS -> FAIL` and the like, when the overall verdict got worse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict_downgrade: Option<String>,
    /// The configuration (requirements, thresholds) changed between the
    /// reports, so the current one was judged by a different bar.
    #[serde(default)]
    pub config_changed: bool,
    /// What the current report fails or no longer shows although the
    /// baseline did not (1.0.0-rc.2): a test suite that now fails, a gate
    /// that now fails or is now undecided, evidence that is gone. The
    /// overall verdict hides these when the baseline was not a PASS.
    #[serde(default)]
    pub evidence_regressions: Vec<String>,
    /// Differences in what the reports cover, which are no regressions by
    /// themselves (1.0.0-rc.4): a run with `--diff` against a full one, a
    /// requirement whose assertions are now in fewer tests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub has_regressions: bool,
}

/// A gate's message with its measured values left out, so `score 71.0% is
/// below 80%` and `score 70.0% is below 80%` are one gate, not a new one.
/// Digits inside a name (`REQ-2`, `a1.py`) are part of the name.
/// A contract's gate quotes what the command printed, which may hold a time
/// or a process id, so it is known by the contract and its outcome alone. So is
/// that of the test command, of which older reports show the secrets.
fn gate_key(message: &str) -> String {
    let message = &redact_command(message);
    let of_tests = message.strip_prefix("Baseline test command `");
    let message = of_tests
        .and_then(|m| m.rsplit('`').next())
        .unwrap_or(message);
    let message = match message.strip_prefix("Behavioral contract `") {
        Some(rest) => {
            let outcome = rest
                .find("` (")
                .and_then(|name| rest[name..].find(": ").map(|end| name + end));
            &message[..outcome.map_or(message.len(), |end| end + message.len() - rest.len())]
        }
        None => message,
    };
    // `in 0.06s`, and over a minute `in 61.01s (0:01:01)`.
    let of_time = |c: char| c.is_ascii_digit() || ".:smhnu\u{b5}".contains(c);
    let words = message.split_whitespace().map(|w| {
        let bare = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let is_time = bare.starts_with(|c: char| c.is_ascii_digit()) && bare.chars().all(of_time);
        match is_time || bare.parse::<f64>().is_ok() {
            true => "#",
            false => w,
        }
    });
    let mut words: Vec<&str> = words.collect();
    words.dedup_by(|a, b| *a == "#" && a == b);
    words.join(" ")
}

/// See [`ReportDiff::evidence_regressions`].
fn evidence_regressions(
    baseline: &VerificationReport,
    current: &VerificationReport,
) -> Vec<String> {
    let mut out = Vec::new();
    match (&baseline.test_run, &current.test_run) {
        (Some(b), Some(c)) if b.passed && !c.passed => {
            out.push("the test suite passed and now fails".to_string());
        }
        (Some(b), Some(_))
            if b.passed
                && gate_in(&baseline.inconclusive_gates).is_none()
                && gate_in(&current.inconclusive_gates).is_some() =>
        {
            out.push(
                "the test suite passed, and now its command exits 0 although tests failed"
                    .to_string(),
            );
        }
        (Some(_), None) => out.push("the test suite is no longer run".to_string()),
        _ => {}
    }
    for (what, before, after) in [
        (
            "mutation testing",
            baseline.mutation.is_some(),
            current.mutation.is_some(),
        ),
        (
            "coverage",
            baseline.runtime_evidence.is_some(),
            current.runtime_evidence.is_some(),
        ),
    ] {
        if before && !after {
            out.push(format!("{what} evidence is gone"));
        }
    }
    if let (Some(b), Some(c)) = (&baseline.mutation, &current.mutation) {
        // A change to a README leaves nothing to mutate.
        let nothing_to_test = current.diff_base.is_some() && c.eligible_candidates == 0;
        if b.conclusive_score_pct.is_some() && c.conclusive_score_pct.is_none() && !nothing_to_test
        {
            out.push("mutation testing no longer gives a score".to_string());
        }
    }
    if baseline.test_cases_found > 0 && current.test_cases_found == 0 {
        out.push(format!(
            "{} tests were found and now none",
            baseline.test_cases_found
        ));
    }
    let before: HashMap<&str, _> = baseline
        .requirements
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    for c in &current.requirements {
        let Some(b) = before.get(c.id.as_str()) else {
            continue;
        };
        if c.evidence_level < b.evidence_level {
            out.push(format!(
                "{}: evidence was `{}` and is now `{}`",
                c.id,
                b.evidence_level.label(),
                c.evidence_level.label()
            ));
        }
        // With its assertions kept, see `scope_notes`.
        let (was, is) = (b.matched_tests.len(), c.matched_tests.len());
        if is < was && c.total_assertions < b.total_assertions {
            out.push(format!(
                "{}: {was} tests with {} assertions were mapped to it and now {is} with {}",
                c.id, b.total_assertions, c.total_assertions
            ));
        }
    }
    for b in &baseline.contract_results {
        let now = current
            .contract_results
            .iter()
            .find(|c| c.name == b.name && c.requirement_id == b.requirement_id);
        let held = b.outcome == crate::model::ContractOutcome::Passed;
        match now {
            None => out.push(format!("contract `{}` is no longer checked", b.name)),
            Some(c) if held && c.outcome != crate::model::ContractOutcome::Passed => {
                out.push(format!("contract `{}` held and no longer does", b.name));
            }
            Some(_) => {}
        }
    }
    let keys = |gates: &[String]| gates.iter().map(|g| gate_key(g)).collect::<HashSet<_>>();
    let failed = keys(&baseline.threshold_failures);
    for g in &current.threshold_failures {
        if !failed.contains(&gate_key(g)) {
            out.push(format!("a gate now fails: {}", redact_command(g)));
        }
    }
    // A gate that was failing and is now undecided has not got worse.
    let undecided = keys(&baseline.inconclusive_gates);
    for g in &current.inconclusive_gates {
        if !undecided.contains(&gate_key(g)) && !failed.contains(&gate_key(g)) {
            out.push(format!("a gate is now undecided: {}", redact_command(g)));
        }
    }
    out
}

/// See [`ReportDiff::notes`].
fn scope_notes(baseline: &VerificationReport, current: &VerificationReport) -> Vec<String> {
    let mut out = Vec::new();
    // Two tests made into one keep their assertions.
    for c in &current.requirements {
        let Some(b) = baseline.requirements.iter().find(|b| b.id == c.id) else {
            continue;
        };
        let (was, is) = (b.matched_tests.len(), c.matched_tests.len());
        if is < was && c.total_assertions >= b.total_assertions {
            out.push(format!(
                "{}: {was} tests were mapped to it and now {is}, with no fewer assertions",
                c.id
            ));
        }
    }
    // No gate is about these: a test nobody mapped can go for a good reason.
    let (was, is) = (baseline.test_cases_found, current.test_cases_found);
    if is < was && is > 0 {
        out.push(format!(
            "{was} tests were found before and {is} now: look at what was removed when it was not meant to go"
        ));
    }
    if let (Some(b), Some(c)) = (&baseline.runtime_evidence, &current.runtime_evidence)
        && let (Some(was), Some(is)) = (b.line_coverage_pct, c.line_coverage_pct)
        && is < was
    {
        out.push(format!(
            "line coverage was {was:.1}% and is now {is:.1}% ({} of {} lines before, {} of {} now)",
            b.total_lines_executed,
            b.total_lines_instrumented,
            c.total_lines_executed,
            c.total_lines_instrumented
        ));
    }
    let (was, is) = (baseline.suppressed_findings, current.suppressed_findings);
    if is > was {
        out.push(format!(
            "findings suppressed in the source: {was} before, {is} now: a finding listed as resolved may only be hidden"
        ));
    }
    if baseline.diff_base.is_none()
        && let Some(base) = &current.diff_base
    {
        out.push(format!(
            "the baseline covers the whole project and the current report only the changes since {base}: what lies outside them was not compared"
        ));
    }
    // What the current report does not show, whether or not that is new.
    out.extend(crate::limitations::of_report(current));
    out
}

fn verdict_rank(v: crate::model::Verdict) -> u8 {
    match v {
        crate::model::Verdict::Fail => 0,
        crate::model::Verdict::Inconclusive => 1,
        crate::model::Verdict::Pass => 2,
    }
}

/// The findings of `these` that `those` does not have. A finding is known
/// by its file, rule, symbol and source line, not by where the line now is:
/// a comment added above it makes no new finding. Of several alike, as many
/// are new as there are more of them, the last ones.
fn beyond(these: &[Finding], those: &[Finding]) -> Vec<Finding> {
    let key = |f: &Finding| {
        (
            f.file.clone(),
            f.kind.slug(),
            f.symbol.clone(),
            f.snippet.trim().to_string(),
        )
    };
    let mut left: HashMap<_, usize> = HashMap::new();
    for f in those {
        *left.entry(key(f)).or_default() += 1;
    }
    these
        .iter()
        .filter(|f| match left.get_mut(&key(f)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect()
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

    let new_findings = beyond(&current.findings, &baseline.findings);
    // A report limited to a diff does not show that a finding outside it is
    // resolved.
    let narrower = current.diff_base.is_some() && baseline.diff_base != current.diff_base;
    let resolved_findings = if narrower {
        Vec::new()
    } else {
        beyond(&baseline.findings, &current.findings)
    };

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
            // A requirement that is known to fail now is no better off than
            // one of which nothing was known, and the other way round.
            let fails_now =
                req.status == RequirementStatus::Failed && old_status != RequirementStatus::Failed;
            if new_rank < old_rank || fails_now {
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
                    baseline
                        .source_tree_hash
                        .chars()
                        .take(12)
                        .collect::<String>(),
                    req.status.label()
                ));
            }
        }
    }

    let current_ids: HashSet<&str> = current.requirements.iter().map(|r| r.id.as_str()).collect();
    let removed_requirements: Vec<String> = baseline
        .requirements
        .iter()
        .filter(|r| !current_ids.contains(r.id.as_str()))
        .map(|r| format!("{} (was {})", r.id, r.status.label()))
        .collect();
    let verdict_downgrade = (verdict_rank(current.verdict) < verdict_rank(baseline.verdict))
        .then(|| format!("{:?} -> {:?}", baseline.verdict, current.verdict).to_uppercase());
    let config_changed = baseline.manifest.config_digest != current.manifest.config_digest;

    let has_new_blocker = new_findings
        .iter()
        .any(|f| matches!(f.severity, Severity::Critical | Severity::High));
    let mut_regressed = mutation_score_delta.is_some_and(|d| d < -0.5);

    let evidence_regressions = evidence_regressions(baseline, current);

    let has_regressions = !regressed_requirements.is_empty()
        || !evidence_regressions.is_empty()
        || !invalidated_requirements.is_empty()
        || !removed_requirements.is_empty()
        || verdict_downgrade.is_some()
        || config_changed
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
        removed_requirements,
        verdict_downgrade,
        config_changed,
        evidence_regressions,
        notes: scope_notes(baseline, current),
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
        crate::term::md_inline(&diff.baseline_project),
        crate::term::md_inline(&diff.current_project),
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
            out.push_str(&format!("  ✗ {}\n", crate::term::sanitize(r)));
        }
        out.push('\n');
    }

    if let Some(v) = &diff.verdict_downgrade {
        out.push_str(&format!("{} {v}\n\n", "Verdict Downgraded:".red().bold()));
    }
    if diff.config_changed {
        out.push_str(&format!(
            "{} the current report was judged under a different codeproof.toml\n\n",
            "Configuration Changed:".yellow().bold()
        ));
    }
    for n in &diff.notes {
        out.push_str(&format!(
            "{} {}\n\n",
            "Note:".bold(),
            crate::term::sanitize(n)
        ));
    }
    if !diff.evidence_regressions.is_empty() {
        out.push_str(&format!("{}\n", "Evidence Regressions".red().bold()));
        for r in &diff.evidence_regressions {
            out.push_str(&format!("  ✗ {}\n", crate::term::sanitize(r)));
        }
        out.push('\n');
    }
    if !diff.removed_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Removed Requirements".red().bold()));
        for r in &diff.removed_requirements {
            out.push_str(&format!("  ✗ {}\n", crate::term::sanitize(r)));
        }
        out.push('\n');
    }

    if !diff.invalidated_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Invalidated Requirements".yellow().bold()));
        for r in &diff.invalidated_requirements {
            out.push_str(&format!("  ! {}\n", crate::term::sanitize(r)));
        }
        out.push('\n');
    }

    if !diff.improved_requirements.is_empty() {
        out.push_str(&format!("{}\n", "Improved Requirements".green().bold()));
        for r in &diff.improved_requirements {
            out.push_str(&format!("  ✓ {}\n", crate::term::sanitize(r)));
        }
        out.push('\n');
    }

    if !diff.new_findings.is_empty() {
        out.push_str(&format!("{}\n", "New Integrity Findings".yellow().bold()));
        for f in &diff.new_findings {
            out.push_str(&format!(
                "  [{}] {}:{} — {}\n",
                f.severity.label(),
                crate::term::sanitize(&f.file),
                f.line,
                crate::term::sanitize(&f.message)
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
        crate::term::md_inline(&diff.baseline_project),
        crate::term::md_inline(&diff.current_project),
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
            out.push_str(&format!("- {}\n", crate::term::md_text(r)));
        }
        out.push('\n');
    }
    if let Some(v) = &diff.verdict_downgrade {
        out.push_str(&format!(
            "**Verdict downgraded:** `{}`\n\n",
            crate::term::md_inline(v)
        ));
    }
    if diff.config_changed {
        out.push_str("**Configuration changed:** the current report was judged under a different `codeproof.toml`.\n\n");
    }
    for n in &diff.notes {
        out.push_str(&format!("**Note:** {}\n\n", crate::term::md_text(n)));
    }
    if !diff.evidence_regressions.is_empty() {
        out.push_str("### Evidence Regressions\n");
        for r in &diff.evidence_regressions {
            out.push_str(&format!("- {}\n", crate::term::md_text(r)));
        }
        out.push('\n');
    }
    if !diff.removed_requirements.is_empty() {
        out.push_str("### Removed Requirements\n");
        for r in &diff.removed_requirements {
            out.push_str(&format!("- {}\n", crate::term::md_text(r)));
        }
        out.push('\n');
    }
    if !diff.invalidated_requirements.is_empty() {
        out.push_str("### Invalidated Requirements\n");
        for r in &diff.invalidated_requirements {
            out.push_str(&format!("- {}\n", crate::term::md_text(r)));
        }
        out.push('\n');
    }
    if !diff.improved_requirements.is_empty() {
        out.push_str("### Improved Requirements\n");
        for r in &diff.improved_requirements {
            out.push_str(&format!("- {}\n", crate::term::md_text(r)));
        }
        out.push('\n');
    }
    if !diff.new_findings.is_empty() {
        const SHOWN: usize = 50;
        out.push_str("### New Findings\n");
        for f in diff.new_findings.iter().take(SHOWN) {
            out.push_str(&format!(
                "- **{}** `{}:{}` — {}\n",
                f.severity.label(),
                crate::term::md_inline(&f.file),
                f.line,
                crate::term::md_text(&f.message)
            ));
        }
        if diff.new_findings.len() > SHOWN {
            out.push_str(&format!(
                "- … and {} more\n",
                diff.new_findings.len() - SHOWN
            ));
        }
        out.push('\n');
    }
    out
}
