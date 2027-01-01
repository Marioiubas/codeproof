use crate::model::{
    ContractOutcome, EvidenceStatus, Finding, MutantStatus, MutationSummary, Severity, Verdict,
    VerificationReport,
};
use crate::run_outcome::gate_in;
use crate::verifier::saw_no_test;
use owo_colors::OwoColorize;

/// Renders a rich Unicode terminal verification report.
pub fn render_terminal(report: &VerificationReport) -> String {
    let mut out = String::new();

    let header_bar = "═".repeat(66);
    out.push_str(&format!("╔{header_bar}╗\n"));
    let verdict_badge = match report.verdict {
        Verdict::Pass => "PASS".green().bold().to_string(),
        Verdict::Fail => "FAIL".red().bold().to_string(),
        Verdict::Inconclusive => "INCONCLUSIVE".yellow().bold().to_string(),
    };
    let short_hash = crate::term::short(&report.proof_hash, 12);
    out.push_str(&format!(
        "║ {}  ·  {}  ·  Verdict: {}\n",
        "CodeProof Verification Report".bold(),
        crate::term::sanitize(&report.project_name).cyan(),
        verdict_badge,
    ));
    out.push_str(&format!("║ Evidence: {}\n", evidence_summary(report)));
    let digest_label = match &report.signature {
        Some(sig) => format!(
            "Signature by {} {} (check it with `check-proof --verify-key`)",
            crate::term::sanitize(&sig.algorithm),
            crate::term::sanitize(&sig.key_id)
        ),
        None => format!("Digest (unsigned): {}", short_hash.dimmed()),
    };
    out.push_str(&format!(
        "║ {}  |  Files: {}  |  Tests discovered: {}\n",
        digest_label, report.files_scanned, report.test_cases_found
    ));
    out.push_str(&format!(
        "║ Exec Mode: {}  |  Scope: {}  |  Suppressed: {}\n",
        report.manifest.environment.execution_mode.label(),
        crate::term::sanitize(report.diff_base.as_deref().unwrap_or("full repo")).dimmed(),
        report.suppressed_findings
    ));
    out.push_str(&format!("╚{header_bar}╝\n\n"));

    let test_status = match &report.test_run {
        // Every outcome carries the run's duration, so a slow suite shows
        // in the output whether it passed or not.
        Some(tr) if tr.timed_out => format!("TIMEOUT after {} ms (inconclusive)", tr.duration_ms)
            .yellow()
            .bold()
            .to_string(),
        Some(tr) if tr.zero_tests_detected => format!(
            "ZERO TESTS EXECUTED in {} ms (inconclusive)",
            tr.duration_ms
        )
        .yellow()
        .bold()
        .to_string(),
        // Else nothing says that what is shown is not all.
        Some(tr) if tr.passed && gate_in(&report.inconclusive_gates).is_some() => format!(
            "EXIT 0, FAILURES REPORTED ({} ms, inconclusive)",
            tr.duration_ms
        )
        .yellow()
        .bold()
        .to_string(),
        Some(tr) if tr.passed => {
            let cut = match tr.output_truncated {
                true => "; long output, of which the middle was not kept",
                false => "",
            };
            let took = format!("({} ms{cut}", tr.duration_ms);
            match saw_no_test(report) {
                true => format!("EXIT 0, NO TEST SEEN {took}; inconclusive)")
                    .yellow()
                    .to_string(),
                false => format!("PASS {took})").green().to_string(),
            }
        }
        Some(tr) => format!("FAIL (exit {}, {} ms)", tr.exit_code, tr.duration_ms)
            .red()
            .to_string(),
        None => "NOT EXECUTED".yellow().to_string(),
    };
    let mut_status = match &report.mutation {
        Some(m) => {
            let score_txt = match m.conclusive_score_pct {
                Some(s) => format!("{s:.1}%"),
                None => "INCONCLUSIVE (0 conclusive)".to_string(),
            };
            let mut extra = String::new();
            if m.coverage_guided {
                extra.push_str(&format!(
                    ", cov-guided {}",
                    m.prioritized_covered_candidates
                ));
            }
            if m.fast_fail_kills > 0 {
                extra.push_str(&format!(", {} fast-fail kills", m.fast_fail_kills));
            }
            format!(
                "{score_txt} ({} killed / {} survived / {} timeout / {} compile_err / {} infra_err / {} eligible, {} cached{extra})",
                m.killed,
                m.survived,
                m.timeouts,
                m.compile_errors,
                m.infra_errors,
                m.eligible_candidates,
                m.cached_hits
            )
        }
        None => "not run (pass --mutate)".dimmed().to_string(),
    };
    let verified_count = report
        .requirements
        .iter()
        .filter(|r| r.status == EvidenceStatus::Verified)
        .count();
    out.push_str(&format!("  Test Suite       : {test_status}\n"));
    out.push_str(&format!("  Mutation Score   : {mut_status}\n"));
    out.push_str(&format!(
        "  Requirements     : {verified_count}/{}\n",
        report.requirements.len()
    ));
    out.push_str(&format!("  Integrity Alerts : {}\n", report.findings.len()));
    if let Some(ref qm) = report.quality_metrics {
        out.push_str(&format!(
            "  Quality Metrics  : {:.2} assertions/test  ·  avg complexity {:.2} (max {})\n",
            qm.avg_assertions_per_test, qm.avg_function_complexity, qm.max_function_complexity
        ));
    }
    if let Some(ref rt) = report.runtime_evidence {
        let line_s = rt
            .line_coverage_pct
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "N/A".to_string());
        let branch_s = rt
            .branch_coverage_pct
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "N/A".to_string());
        out.push_str(&format!(
            "  Runtime Coverage : lines {line_s} ({}/{}), branches {branch_s} ({}/{})  [{}]\n",
            rt.total_lines_executed,
            rt.total_lines_instrumented,
            rt.total_branches_executed,
            rt.total_branches_instrumented,
            rt.attribution.label()
        ));
    }
    if !report.contract_results.is_empty() {
        let passed = report
            .contract_results
            .iter()
            .filter(|c| c.outcome == ContractOutcome::Passed)
            .count();
        out.push_str(&format!(
            "  Contracts        : {passed}/{} passed\n",
            report.contract_results.len()
        ));
    }
    out.push('\n');

    if !report.requirements.is_empty() {
        out.push_str(&format!(
            "{}\n",
            "Requirements Traceability".bold().underline()
        ));
        for req in &report.requirements {
            let status_str = match req.status {
                EvidenceStatus::Verified => "Verified".green().bold().to_string(),
                EvidenceStatus::Weak => "Weak".yellow().bold().to_string(),
                EvidenceStatus::Failed => "Failed".red().bold().to_string(),
                EvidenceStatus::Inconclusive => "Inconclusive".yellow().bold().to_string(),
                EvidenceStatus::NotTested => "NotTested".yellow().to_string(),
                EvidenceStatus::NotApplicable => "NotApplicable".dimmed().to_string(),
            };
            let status_str = if req.evidence_level == crate::model::EvidenceLevel::None {
                status_str
            } else {
                format!("{status_str} · {}", req.evidence_level.label())
            };
            let cov_note = req
                .coverage_evidence
                .as_ref()
                .and_then(|c| c.line_coverage_pct)
                .map(|p| format!("  cov: {p:.0}%"))
                .unwrap_or_default();
            let mut_note = req
                .mutation_evidence
                .as_ref()
                .and_then(|m| m.conclusive_score_pct)
                .map(|p| format!("  mut: {p:.0}%"))
                .unwrap_or_default();
            out.push_str(&format!(
                "  {:<10} {:<36} [{}]  tests: {}  assertions: {}  runtime: {}{}{}\n",
                crate::term::sanitize(&req.id).bold(),
                truncate(&crate::term::sanitize(&req.title), 36),
                status_str,
                req.matched_tests.len(),
                req.total_assertions,
                req.runtime_evidence.label(),
                cov_note,
                mut_note
            ));
            for reason in &req.reasons {
                out.push_str(&format!(
                    "             └─ {}\n",
                    crate::term::sanitize(reason).dimmed()
                ));
            }
        }
        out.push('\n');
    }

    if !report.findings.is_empty() {
        out.push_str(&render_findings_terminal(&report.findings));
        out.push('\n');
    }

    if let Some(ref mut_summary) = report.mutation {
        let survivors: Vec<_> = mut_summary
            .results
            .iter()
            .filter(|r| r.status == MutantStatus::Survived)
            .collect();
        if !survivors.is_empty() {
            out.push_str(&format!(
                "{}\n",
                "Surviving Mutants (Test Suite Blind Spots)"
                    .bold()
                    .underline()
            ));
            for r in survivors {
                out.push_str(&format!(
                    "  {} {}:{}  {} -> {}  ({})\n",
                    "SURVIVED".yellow().bold(),
                    crate::term::sanitize(&r.mutant.file),
                    r.mutant.line,
                    crate::term::sanitize(&r.mutant.original).red(),
                    crate::term::sanitize(&r.mutant.replacement).green(),
                    crate::term::sanitize(&r.mutant.operator).dimmed()
                ));
            }
            out.push('\n');
        }
    }

    if !report.contract_results.is_empty() {
        out.push_str(&format!("{}\n", "Behavioral Contracts".bold().underline()));
        for cr in &report.contract_results {
            let tag = match cr.outcome {
                ContractOutcome::Passed => "PASS".green().bold().to_string(),
                ContractOutcome::Failed | ContractOutcome::Error => {
                    cr.outcome.label().red().bold().to_string()
                }
                ContractOutcome::Skipped => "SKIPPED".yellow().to_string(),
            };
            out.push_str(&format!(
                "  [{tag}] {} ({}) -> {} ({} ms): {}\n",
                crate::term::sanitize(&cr.name),
                crate::term::sanitize(&cr.requirement_id),
                crate::term::sanitize(&cr.target),
                cr.duration_ms,
                crate::term::sanitize(&cr.message)
            ));
        }
        out.push('\n');
    }

    if !report.threshold_failures.is_empty() {
        out.push_str(&format!("{}\n", "Gate Failures".red().bold().underline()));
        for tf in &report.threshold_failures {
            out.push_str(&format!("  {} {}\n", "✗".red(), crate::term::sanitize(tf)));
        }
        out.push('\n');
    }

    if !report.inconclusive_gates.is_empty() {
        out.push_str(&format!(
            "{}\n",
            "Inconclusive / Missing Evidence Gates"
                .yellow()
                .bold()
                .underline()
        ));
        for ig in &report.inconclusive_gates {
            out.push_str(&format!(
                "  {} {}\n",
                "?".yellow(),
                crate::term::sanitize(ig)
            ));
        }
        out.push('\n');
    }

    let limitations = crate::limitations::of_report(report);
    if !limitations.is_empty() {
        out.push_str(&format!("{}\n", "Limitations".bold().underline()));
        for l in &limitations {
            out.push_str(&format!("  - {}\n", crate::term::sanitize(l)));
        }
        out.push('\n');
    }

    out
}

/// Renders standalone findings list for `codeproof scan`.
pub fn render_findings_terminal(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return format!("{} No static integrity issues found.\n", "✓".green().bold());
    }
    let mut out = format!(
        "{}\n",
        "Integrity & Test-Quality Findings".bold().underline()
    );
    for f in findings {
        let sev = match f.severity {
            Severity::Critical => f.severity.label().red().bold().to_string(),
            Severity::High => f.severity.label().yellow().bold().to_string(),
            Severity::Medium => f.severity.label().cyan().to_string(),
            Severity::Low => f.severity.label().dimmed().to_string(),
        };
        out.push_str(&format!(
            "  [{sev}] {} [{}]  {}:{}:{} — {}\n",
            f.kind.label().bold(),
            f.confidence.label(),
            crate::term::sanitize(&f.file),
            f.line,
            f.column,
            crate::term::sanitize(&f.message)
        ));
        if !f.snippet.is_empty() {
            out.push_str(&format!(
                "           {}\n",
                crate::term::sanitize(&f.snippet).dimmed()
            ));
        }
    }
    out
}

/// Renders standalone mutation summary for `codeproof mutate`.
pub fn render_mutation_terminal(summary: &MutationSummary) -> String {
    let mut out = String::new();
    let score_str = match summary.conclusive_score_pct {
        Some(s) => format!("{s:.1}%"),
        None => "INCONCLUSIVE".to_string(),
    };
    out.push_str(&format!(
        "{}  Conclusive Score: {}  (eligible: {}, tested: {}, killed: {}, survived: {}, timeouts: {}, compile_err: {}, infra_err: {})\n\n",
        "Mutation Summary".bold(),
        score_str,
        summary.eligible_candidates,
        summary.tested,
        summary.killed,
        summary.survived,
        summary.timeouts,
        summary.compile_errors,
        summary.infra_errors
    ));
    for r in &summary.results {
        let tag = match r.status {
            MutantStatus::Killed => "KILLED".green().to_string(),
            MutantStatus::Timeout => "TIMEOUT (inconclusive)".yellow().to_string(),
            MutantStatus::Survived => "SURVIVED".yellow().bold().to_string(),
            MutantStatus::CompileError => "COMPILE_ERR".dimmed().to_string(),
            MutantStatus::InfraError => "INFRA_ERR".red().to_string(),
        };
        out.push_str(&format!(
            "  [{tag}] {} ({} ms)\n",
            crate::term::sanitize(&r.mutant.description),
            r.duration_ms
        ));
    }
    if !summary.out_of_scope.is_empty() {
        out.push_str(&format!(
            "\n  Out of the impact scope: {} mutant(s) on changed lines not tested\n",
            summary.out_of_scope.len()
        ));
        for s in &summary.out_of_scope {
            out.push_str(&format!(
                "    {}:{}  {}  ({})\n",
                crate::term::sanitize(&s.file),
                s.line,
                crate::term::sanitize(&s.operator),
                crate::term::sanitize(&s.reason)
            ));
        }
    }
    out
}

/// Renders a GitHub Pull Request friendly Markdown verification comment.
pub fn render_markdown(report: &VerificationReport) -> String {
    let mut out = String::new();
    let badge = report.verdict.label();
    let verified_count = report
        .requirements
        .iter()
        .filter(|r| r.status == EvidenceStatus::Verified)
        .count();

    out.push_str(&format!(
        "## CodeProof Verification Report — `{}` ({badge})\n\n",
        crate::term::md_inline(&report.project_name)
    ));
    let digest_md = match &report.signature {
        Some(sig) => format!(
            "**Artifact Digest (signature by {} `key_id={}`, not verified here):** `{}`",
            crate::term::md_text(&sig.algorithm),
            crate::term::md_inline(&sig.key_id),
            crate::term::short(&report.proof_hash, 16)
        ),
        None => format!(
            "**Artifact Digest (unsigned):** `{}`",
            crate::term::short(&report.proof_hash, 16)
        ),
    };
    out.push_str(&format!(
        "- **Evidence:** {}\n- **Heuristic score (advisory, not the verdict):** `{}/100`\n- {}\n- **Source Tree Hash:** `{}`\n- **Execution Mode:** `{}`\n",
        evidence_summary(report),
        report.trust_score,
        digest_md,
        crate::term::md_inline(crate::term::short(&report.source_tree_hash, 16)),
        report.manifest.environment.execution_mode.label()
    ));
    if let Some(ref tr) = report.test_run {
        out.push_str(&format!(
            "- **Baseline Tests (`{}`):** {} ({} ms)\n",
            crate::term::md_inline(&tr.command),
            if tr.timed_out {
                "TIMEOUT"
            } else if tr.zero_tests_detected {
                "ZERO TESTS"
            } else if tr.passed && gate_in(&report.inconclusive_gates).is_some() {
                "EXIT 0, FAILURES REPORTED"
            } else if tr.passed && saw_no_test(report) {
                "EXIT 0, NO TEST SEEN"
            } else if tr.passed {
                "PASS"
            } else {
                "FAIL"
            },
            tr.duration_ms
        ));
        for r in &tr.refused_results {
            out.push_str(&format!(
                "- **Results file not used:** {}\n",
                crate::term::md_text(r)
            ));
        }
    }
    if let Some(ref m) = report.mutation {
        let score_txt = m
            .conclusive_score_pct
            .map(|s| format!("{s:.1}%"))
            .unwrap_or_else(|| "INCONCLUSIVE".to_string());
        out.push_str(&format!(
            "- **Conclusive Mutation Score:** `{score_txt}` ({} killed / {} survived / {} inconclusive / {} eligible)\n",
            m.killed,
            m.survived,
            m.timeouts + m.compile_errors + m.infra_errors,
            m.eligible_candidates
        ));
    }
    if let Some(ref rt) = report.runtime_evidence {
        let line_s = rt
            .line_coverage_pct
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "N/A".to_string());
        let branch_s = rt
            .branch_coverage_pct
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| "N/A".to_string());
        out.push_str(&format!(
            "- **Runtime Coverage ({}):** lines `{line_s}` ({}/{}), branches `{branch_s}` ({}/{})\n",
            rt.attribution.label(),
            rt.total_lines_executed,
            rt.total_lines_instrumented,
            rt.total_branches_executed,
            rt.total_branches_instrumented
        ));
    }
    out.push_str(&format!(
        "- **Requirements Verified:** `{verified_count}/{}`\n\n",
        report.requirements.len()
    ));

    if !report.requirements.is_empty() {
        out.push_str("### Requirements Traceability\n\n");
        out.push_str(
            "| ID | Requirement | Status | Evidence | Runtime | Tests | Assertions | Notes |\n",
        );
        out.push_str("| --- | --- | --- | --- | --- | ---: | ---: | --- |\n");
        for req in &report.requirements {
            let notes = if req.reasons.is_empty() {
                "—".to_string()
            } else {
                crate::term::md_text(&req.reasons.join("; "))
            };
            out.push_str(&format!(
                "| `{}` | {} | **{}** | {} | `{}` | {} | {} | {} |\n",
                crate::term::md_inline(&req.id),
                crate::term::md_text(&req.title),
                req.status.label(),
                req.evidence_level.label(),
                req.runtime_evidence.label(),
                req.matched_tests.len(),
                req.total_assertions,
                notes
            ));
        }
        out.push('\n');
    }

    // Why the verdict is what it is: the terminal says so, and so must the
    // Markdown a PR comment is built from (1.0.0-rc.1 audit).
    if !report.threshold_failures.is_empty() {
        out.push_str("### Gate Failures\n\n");
        for tf in &report.threshold_failures {
            out.push_str(&format!("- {}\n", crate::term::md_text(tf)));
        }
        out.push('\n');
    }
    if !report.inconclusive_gates.is_empty() {
        out.push_str("### Inconclusive / Missing Evidence\n\n");
        for ig in &report.inconclusive_gates {
            out.push_str(&format!("- {}\n", crate::term::md_text(ig)));
        }
        out.push('\n');
    }
    let limitations = crate::limitations::of_report(report);
    if !limitations.is_empty() {
        out.push_str("### Limitations\n\n");
        for l in &limitations {
            out.push_str(&format!("- {}\n", crate::term::md_text(l)));
        }
        out.push('\n');
    }

    if !report.findings.is_empty() {
        out.push_str("### Integrity Findings\n\n");
        out.push_str("| Severity | Type | Location | Detail |\n");
        out.push_str("| --- | --- | --- | --- |\n");
        for f in &report.findings {
            out.push_str(&format!(
                "| {} | {} | `{}:{}` | {} |\n",
                f.severity.label(),
                f.kind.label(),
                crate::term::md_inline(&f.file),
                f.line,
                crate::term::md_text(&f.message)
            ));
        }
        out.push('\n');
    }

    if !report.contract_results.is_empty() {
        out.push_str("### Behavioral Contracts\n\n");
        out.push_str("| Contract | Requirement | Outcome | Target | Message |\n");
        out.push_str("| --- | --- | --- | --- | --- |\n");
        for cr in &report.contract_results {
            out.push_str(&format!(
                "| {} | `{}` | **{}** | `{}` | {} |\n",
                crate::term::md_text(&cr.name),
                crate::term::md_inline(&cr.requirement_id),
                cr.outcome.label(),
                crate::term::md_inline(&cr.target),
                crate::term::md_text(&cr.message)
            ));
        }
        out.push('\n');
    }

    if let Some(ref m) = report.mutation {
        let survivors: Vec<_> = m
            .results
            .iter()
            .filter(|r| r.status == MutantStatus::Survived)
            .collect();
        if !survivors.is_empty() {
            out.push_str("### Surviving Mutants\n\n");
            for r in survivors {
                out.push_str(&format!(
                    "- `{}:{}` `{}` -> `{}` (`{}`)\n",
                    crate::term::md_inline(&r.mutant.file),
                    r.mutant.line,
                    crate::term::md_inline(&r.mutant.original),
                    crate::term::md_inline(&r.mutant.replacement),
                    crate::term::md_inline(&r.mutant.operator)
                ));
            }
            out.push('\n');
        }
    }

    out
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let clipped: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{clipped}...")
    }
}

fn is_tested(r: &crate::model::RequirementResult) -> bool {
    use crate::model::EvidenceLevel::{Confirmed, Tested};
    matches!(r.evidence_level, Confirmed | Tested)
}

/// One line naming the evidence classes this report actually collected, so a
/// PASS can never be read as stronger than what backs it.
pub fn evidence_summary(report: &VerificationReport) -> String {
    let mut parts = vec!["static analysis".to_string()];
    match &report.test_run {
        Some(tr) => match &tr.observed_tests {
            // Gradle kept them, and they count against a test only.
            Some(obs) if obs.formats.is_empty() => parts.push(
                "test suite exit code, and the failures and skips in the results of an earlier run"
                    .to_string(),
            ),
            Some(obs) => parts.push(format!(
                "per-test results ({}, {} passed)",
                crate::term::md_text(&obs.formats.join("+")),
                obs.passed_count()
            )),
            // `unittest -v` and `minitest -v` are read for single tests.
            None if report.requirements.iter().any(is_tested) => {
                parts.push("per-test lines of the runner".to_string());
            }
            None => parts.push("test suite exit code only".to_string()),
        },
        None => parts.push("tests: not run".to_string()),
    }
    parts.push(match &report.mutation {
        Some(m) => match m.conclusive_score_pct {
            Some(score) => format!(
                "mutation {score:.0}% ({} conclusive)",
                m.killed + m.survived
            ),
            None => "mutation: inconclusive".to_string(),
        },
        None => "mutation: not run".to_string(),
    });
    parts.push(if report.runtime_evidence.is_some() {
        "coverage".to_string()
    } else {
        "coverage: not collected".to_string()
    });
    let mut levels = [0usize; 3];
    for r in &report.requirements {
        match r.evidence_level {
            crate::model::EvidenceLevel::Confirmed => levels[0] += 1,
            crate::model::EvidenceLevel::Tested => levels[1] += 1,
            crate::model::EvidenceLevel::Traced => levels[2] += 1,
            crate::model::EvidenceLevel::None => {}
        }
    }
    if levels.iter().sum::<usize>() > 0 {
        parts.push(format!(
            "requirements: {} confirmed, {} tested, {} traced",
            levels[0], levels[1], levels[2]
        ));
    }
    if !report.contract_results.is_empty() {
        use crate::model::ContractOutcome::{Error, Failed, Passed, Skipped};
        let count = |outcome| {
            report
                .contract_results
                .iter()
                .filter(|c| c.outcome == outcome)
                .count()
        };
        let mut contracts = format!(
            "contracts: {}/{} passed",
            count(Passed),
            report.contract_results.len()
        );
        for (outcome, what) in [
            (Failed, "failed"),
            (Error, "with an error"),
            (Skipped, "not run"),
        ] {
            match count(outcome) {
                0 => {}
                n => contracts.push_str(&format!(", {n} {what}")),
            }
        }
        parts.push(contracts);
    }
    parts.join(" · ")
}
