use crate::model::{
    ContractOutcome, MutantStatus, RequirementStatus, Severity, Verdict, VerificationReport,
};
use crate::run_outcome::gate_in;
use crate::verifier::saw_no_test;

/// Renders a self-contained single-file HTML verification dashboard.
pub fn render_html(report: &VerificationReport) -> String {
    let verdict_class = match report.verdict {
        Verdict::Pass => "badge-pass",
        Verdict::Fail => "badge-fail",
        Verdict::Inconclusive => "badge-warn",
    };
    let test_badge = match &report.test_run {
        Some(tr) if tr.timed_out => "TIMEOUT".to_string(),
        Some(tr) if tr.zero_tests_detected => "ZERO TESTS".to_string(),
        Some(tr) if tr.passed && gate_in(&report.inconclusive_gates).is_some() => {
            "EXIT 0, FAILURES REPORTED".to_string()
        }
        Some(tr) if tr.passed && saw_no_test(report) => "EXIT 0, NO TEST SEEN".to_string(),
        Some(tr) if tr.passed => format!("PASS ({} ms)", tr.duration_ms),
        Some(tr) => format!("FAIL (exit {})", tr.exit_code),
        None => "NOT EXECUTED".to_string(),
    };
    let mut_score = match &report.mutation {
        Some(m) => {
            let score = m
                .conclusive_score_pct
                .map(|s| format!("{s:.1}%"))
                .unwrap_or_else(|| "INCONCLUSIVE".to_string());
            format!(
                "{score} ({} killed / {} survived / {} inconcl.)",
                m.killed,
                m.survived,
                m.timeouts + m.compile_errors + m.infra_errors
            )
        }
        None => "Not run".to_string(),
    };
    let verified_reqs = report
        .requirements
        .iter()
        .filter(|r| r.status == RequirementStatus::Verified)
        .count();

    let mut req_rows = String::new();
    for r in &report.requirements {
        let status_cls = match r.status {
            RequirementStatus::Verified | RequirementStatus::NotApplicable => "pill-pass",
            RequirementStatus::Weak
            | RequirementStatus::Inconclusive
            | RequirementStatus::NotTested => "pill-warn",
            RequirementStatus::Failed => "pill-fail",
        };
        let notes = if r.reasons.is_empty() {
            "—".to_string()
        } else {
            escape_html(&r.reasons.join("; "))
        };
        req_rows.push_str(&format!(
            "<tr><td><code>{}</code></td><td>{}</td><td><span class=\"pill {status_cls}\">{}</span></td><td>{}</td><td>{}</td><td>{}</td><td>{notes}</td></tr>\n",
            escape_html(&r.id),
            escape_html(&r.title),
            r.status.label(),
            r.evidence_level.label(),
            r.matched_tests.len(),
            r.total_assertions
        ));
    }

    let mut finding_rows = String::new();
    for f in &report.findings {
        let sev_cls = match f.severity {
            Severity::Critical | Severity::High => "pill-fail",
            Severity::Medium => "pill-warn",
            Severity::Low => "pill-pass",
        };
        finding_rows.push_str(&format!(
            "<tr><td><span class=\"pill {sev_cls}\">{}</span></td><td>{}</td><td><code>{}:{}</code></td><td>{}<br><code class=\"snippet\">{}</code></td></tr>\n",
            f.severity.label(),
            escape_html(f.kind.label()),
            escape_html(&f.file),
            f.line,
            escape_html(&f.message),
            escape_html(&f.snippet)
        ));
    }

    let mut mutant_rows = String::new();
    if let Some(ref m) = report.mutation {
        for r in m
            .results
            .iter()
            .filter(|r| r.status == MutantStatus::Survived)
        {
            mutant_rows.push_str(&format!(
                "<tr><td><code>{}:{}</code></td><td><code>{}</code> &rarr; <code>{}</code></td><td><code>{}</code></td></tr>\n",
                escape_html(&r.mutant.file),
                r.mutant.line,
                escape_html(&r.mutant.original),
                escape_html(&r.mutant.replacement),
                escape_html(&r.mutant.operator)
            ));
        }
    }

    let diff_note = report
        .diff_base
        .as_ref()
        .map(|d| format!(" · Diff Base: <code>{}</code>", escape_html(d)))
        .unwrap_or_default();

    let quality_card = match &report.quality_metrics {
        Some(qm) => format!(
            "<div class=\"card\"><div class=\"label\">Assertion Density</div><div class=\"value\">{:.2}/test (max cx {})</div></div>",
            qm.avg_assertions_per_test, qm.max_function_complexity
        ),
        None => String::new(),
    };
    let coverage_card = match &report.runtime_evidence {
        Some(rt) => format!(
            "<div class=\"card\"><div class=\"label\">Runtime Coverage</div><div class=\"value\">{}</div></div>",
            escape_html(
                &rt.line_coverage_pct
                    .map(|p| format!("{p:.1}% lines ({})", rt.attribution.label()))
                    .unwrap_or_else(|| "N/A".to_string())
            )
        ),
        None => String::new(),
    };
    // Why the verdict is what it is (1.0.0-rc.1 audit: only the terminal
    // said so).
    let mut gates_section = String::new();
    let limitations = crate::limitations::of_report(report);
    for (title, items) in [
        ("Gate Failures", &report.threshold_failures),
        (
            "Inconclusive / Missing Evidence",
            &report.inconclusive_gates,
        ),
        ("Limitations", &limitations),
    ] {
        if !items.is_empty() {
            gates_section.push_str(&format!("<h2>{title}</h2>\n<ul>\n"));
            for item in items {
                gates_section.push_str(&format!("<li>{}</li>\n", escape_html(item)));
            }
            gates_section.push_str("</ul>\n");
        }
    }
    let mut contracts_section = String::new();
    if !report.contract_results.is_empty() {
        contracts_section.push_str("<h2>Behavioral Contracts</h2>\n<table><thead><tr><th>Contract</th><th>Req</th><th>Outcome</th><th>Target</th><th>Detail</th></tr></thead><tbody>\n");
        for cr in &report.contract_results {
            let cls = match cr.outcome {
                ContractOutcome::Passed => "pill-pass",
                ContractOutcome::Skipped => "pill-warn",
                ContractOutcome::Failed | ContractOutcome::Error => "pill-fail",
            };
            contracts_section.push_str(&format!(
                "<tr><td>{}</td><td><code>{}</code></td><td><span class=\"pill {cls}\">{}</span></td><td><code>{}</code></td><td>{}</td></tr>\n",
                escape_html(&cr.name),
                escape_html(&cr.requirement_id),
                cr.outcome.label(),
                escape_html(&cr.target),
                escape_html(&cr.message)
            ));
        }
        contracts_section.push_str("</tbody></table>\n");
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CodeProof Report — {project}</title>
<style>
  :root {{ --bg: #0f172a; --card: #1e293b; --border: #334155; --text: #f8fafc; --muted: #94a3b8; --pass: #10b981; --warn: #f59e0b; --fail: #ef4444; }}
  body {{ margin: 0; font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--text); line-height: 1.5; padding: 2rem; }}
  .container {{ max-width: 1080px; margin: 0 auto; }}
  header {{ display: flex; justify-content: space-between; align-items: center; border-bottom: 1px solid var(--border); padding-bottom: 1rem; margin-bottom: 1.5rem; flex-wrap: wrap; gap: 1rem; }}
  .badge {{ padding: 0.35rem 0.9rem; border-radius: 9999px; font-weight: 700; font-size: 0.95rem; }}
  .badge-pass {{ background: rgba(16,185,129,0.2); color: var(--pass); border: 1px solid var(--pass); }}
  .badge-warn {{ background: rgba(245,158,11,0.2); color: var(--warn); border: 1px solid var(--warn); }}
  .badge-fail {{ background: rgba(239,68,68,0.2); color: var(--fail); border: 1px solid var(--fail); }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 1rem; margin-bottom: 2rem; }}
  .card {{ background: var(--card); border: 1px solid var(--border); border-radius: 0.75rem; padding: 1rem 1.25rem; }}
  .card .label {{ font-size: 0.8rem; color: var(--muted); text-transform: uppercase; letter-spacing: 0.04em; }}
  .card .value {{ font-size: 1.35rem; font-weight: 700; margin-top: 0.25rem; }}
  h2 {{ font-size: 1.15rem; margin-top: 2rem; border-bottom: 1px solid var(--border); padding-bottom: 0.4rem; }}
  table {{ width: 100%; border-collapse: collapse; background: var(--card); border-radius: 0.5rem; overflow: hidden; margin-top: 0.75rem; }}
  th, td {{ padding: 0.75rem 0.9rem; text-align: left; border-bottom: 1px solid var(--border); font-size: 0.9rem; vertical-align: top; }}
  th {{ color: var(--muted); font-weight: 600; background: rgba(15,23,42,0.45); }}
  code {{ font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.85em; }}
  .snippet {{ color: var(--muted); display: inline-block; margin-top: 0.25rem; }}
  .pill {{ padding: 0.15rem 0.55rem; border-radius: 0.375rem; font-size: 0.78rem; font-weight: 600; }}
  .pill-pass {{ background: rgba(16,185,129,0.18); color: var(--pass); }}
  .pill-warn {{ background: rgba(245,158,11,0.18); color: var(--warn); }}
  .pill-fail {{ background: rgba(239,68,68,0.18); color: var(--fail); }}
  footer {{ margin-top: 2.5rem; font-size: 0.8rem; color: var(--muted); border-top: 1px solid var(--border); padding-top: 1rem; }}
</style>
</head>
<body>
<div class="container">
  <header>
    <div>
      <h1 style="margin:0;font-size:1.5rem;">CodeProof Verification Report — {project}</h1>
      <div style="color:var(--muted);font-size:0.85rem;margin-top:0.25rem;">
        Tool v{tool_version} · Files: {files_scanned} · Tests: {tests_found} · Suppressed: {suppressed}{diff_note}
      </div>
    </div>
    <span class="badge {verdict_class}">{verdict} · Trust {trust}/100</span>
  </header>

  <section class="grid">
    <div class="card"><div class="label">Trust Score</div><div class="value">{trust}/100</div></div>
    <div class="card"><div class="label">Baseline Tests</div><div class="value">{test_badge}</div></div>
    <div class="card"><div class="label">Mutation Score</div><div class="value">{mut_score}</div></div>
    <div class="card"><div class="label">Requirements</div><div class="value">{verified_reqs}/{total_reqs} Verified</div></div>
    <div class="card"><div class="label">Integrity Alerts</div><div class="value">{findings_count}</div></div>
    {quality_card}
    {coverage_card}
  </section>

  {gates_section}

  <h2>Requirements Traceability</h2>
  <table>
    <thead><tr><th>ID</th><th>Requirement</th><th>Status</th><th>Evidence</th><th>Tests</th><th>Assertions</th><th>Notes</th></tr></thead>
    <tbody>{req_rows_html}</tbody>
  </table>

  <h2>Integrity &amp; Test-Quality Findings</h2>
  <table>
    <thead><tr><th>Severity</th><th>Type</th><th>Location</th><th>Detail</th></tr></thead>
    <tbody>{finding_rows_html}</tbody>
  </table>

  {mutants_section}
  {contracts_section}

  <footer>
    Proof SHA-256: <code>{proof_hash}</code><br>
    Source Tree SHA-256: <code>{source_hash}</code>
  </footer>
</div>
</body>
</html>
"#,
        project = escape_html(&report.project_name),
        tool_version = escape_html(&report.tool_version),
        files_scanned = report.files_scanned,
        tests_found = report.test_cases_found,
        suppressed = report.suppressed_findings,
        diff_note = diff_note,
        verdict_class = verdict_class,
        verdict = report.verdict.label(),
        trust = report.trust_score,
        test_badge = escape_html(&test_badge),
        mut_score = escape_html(&mut_score),
        verified_reqs = verified_reqs,
        total_reqs = report.requirements.len(),
        findings_count = report.findings.len(),
        req_rows_html = if req_rows.is_empty() {
            "<tr><td colspan=\"6\" style=\"color:var(--muted)\">No requirements configured in codeproof.toml.</td></tr>".to_string()
        } else {
            req_rows
        },
        finding_rows_html = if finding_rows.is_empty() {
            "<tr><td colspan=\"4\" style=\"color:var(--pass)\">No integrity issues detected.</td></tr>".to_string()
        } else {
            finding_rows
        },
        mutants_section = if mutant_rows.is_empty() {
            String::new()
        } else {
            format!(
                "<h2>Surviving Mutants</h2>\n<table><thead><tr><th>Location</th><th>Mutation</th><th>Operator</th></tr></thead><tbody>{mutant_rows}</tbody></table>"
            )
        },
        proof_hash = escape_html(&report.proof_hash),
        source_hash = escape_html(&report.source_tree_hash),
        quality_card = quality_card,
        gates_section = gates_section,
    )
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in crate::term::neutralize(&input.replace('\u{1b}', "\\u{1b}")).chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
