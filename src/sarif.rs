use crate::model::{Finding, MutantStatus, MutationSummary, Severity, VerificationReport};
use crate::paths::PathExt as _;
use anyhow::Result;
use serde_json::{Value, json};

/// The base every result URI is relative to: the repository root.
pub const SRCROOT: &str = "%SRCROOT%";

/// Renders a SARIF 2.1.0 document suitable for GitHub Code Scanning upload.
///
/// A file the verifier could not analyse becomes a `CP100` result, as in
/// `scan`, and every gate failure and inconclusive gate is a run-level
/// notification, so code scanning says why the verdict is what it is
/// (1.0.0-rc.1 audit).
pub fn render_sarif(report: &VerificationReport) -> Result<String> {
    let prefix = repo_prefix(std::path::Path::new(&report.root_path));
    let unanalyzed: Vec<(String, String)> = report
        .inconclusive_gates
        .iter()
        .filter_map(|g| g.split_once(": not analysed: "))
        .map(|(file, reason)| (file.to_string(), reason.to_string()))
        .collect();
    let text = render_sarif_scan(
        &report.findings,
        report.mutation.as_ref(),
        &report.tool_version,
        &prefix,
        &unanalyzed,
    )?;
    let limitations = crate::limitations::of_report(report);
    let notifications: Vec<Value> = report
        .threshold_failures
        .iter()
        .map(|t| (t, "error"))
        .chain(report.inconclusive_gates.iter().map(|g| (g, "warning")))
        .chain(limitations.iter().map(|l| (l, "note")))
        .map(|(t, level)| json!({"level": level, "message": {"text": t}}))
        .collect();
    if notifications.is_empty() {
        return Ok(text);
    }
    let mut doc: Value = serde_json::from_str(&text)?;
    doc["runs"][0]["invocations"] = json!([{
        "executionSuccessful": true,
        "toolExecutionNotifications": notifications,
    }]);
    Ok(serde_json::to_string_pretty(&doc)?)
}

/// Renders SARIF 2.1.0 for a set of findings (and optional mutation results),
/// e.g. from a static `scan` that has no full verification report. Paths are
/// taken as relative to the repository root.
pub fn render_sarif_findings(
    findings: &[Finding],
    mutation: Option<&MutationSummary>,
    tool_version: &str,
) -> Result<String> {
    render_sarif_findings_at(findings, mutation, tool_version, "")
}

/// Where `project_root` lies inside its git work tree, as a `/`-terminated
/// relative path (empty at the top level or outside git).
pub fn repo_prefix(project_root: &std::path::Path) -> String {
    let Ok(top) = crate::accept::gate::repo_toplevel(project_root) else {
        return String::new();
    };
    let (Ok(top), Ok(root)) = (top.canonical(), project_root.canonical()) else {
        return String::new();
    };
    match root.strip_prefix(&top) {
        Ok(rel) if rel.as_os_str().is_empty() => String::new(),
        Ok(rel) => format!("{}/", rel.to_string_lossy().replace('\\', "/")),
        Err(_) => String::new(),
    }
}

/// Percent-encodes a relative path for a SARIF `uri` (RFC 3986): unreserved
/// characters and `/` are kept, everything else (spaces, `%`, `#`, `?`,
/// non-ASCII bytes) is encoded.
pub fn encode_uri_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn location(prefix: &str, file: &str, line: usize, column: usize) -> Value {
    json!({
        "physicalLocation": {
            "artifactLocation": {
                "uri": encode_uri_path(&format!("{prefix}{}", file.trim_start_matches("./"))),
                "uriBaseId": SRCROOT
            },
            "region": {
                "startLine": line.max(1),
                "startColumn": column.max(1)
            }
        }
    })
}

/// [`render_sarif_findings`] for a project at `prefix` (see [`repo_prefix`])
/// inside its repository.
pub fn render_sarif_findings_at(
    findings: &[Finding],
    mutation: Option<&MutationSummary>,
    tool_version: &str,
    prefix: &str,
) -> Result<String> {
    render_sarif_scan(findings, mutation, tool_version, prefix, &[])
}

/// [`render_sarif_findings_at`] plus an error-level `CP100` result for each
/// file that could not be analysed, so code scanning never shows it clean.
pub fn render_sarif_scan(
    findings: &[Finding],
    mutation: Option<&MutationSummary>,
    tool_version: &str,
    prefix: &str,
    unanalyzed: &[(String, String)],
) -> Result<String> {
    let rules = crate::rules::sarif_rules();

    let mut results: Vec<Value> = Vec::new();
    for f in findings {
        let level = match f.severity {
            Severity::Critical | Severity::High => "error",
            Severity::Medium => "warning",
            Severity::Low => "note",
        };
        results.push(json!({
            "ruleId": f.kind.rule_id(),
            "level": level,
            "message": { "text": format!("{}: {}", f.kind.label(), f.message) },
            "locations": [location(prefix, &f.file, f.line, f.column)]
        }));
    }

    for (file, reason) in unanalyzed {
        results.push(json!({
            "ruleId": "CP100",
            "level": "error",
            "message": { "text": format!("Not analysed: {reason}. Its findings are unknown.") },
            "locations": [location(prefix, file, 1, 1)]
        }));
    }

    if let Some(mutation) = mutation {
        for mr in mutation
            .results
            .iter()
            .filter(|r| r.status == MutantStatus::Survived)
        {
            results.push(json!({
                "ruleId": "CP101",
                "level": "warning",
                "message": {
                    "text": format!(
                        "Surviving mutant ({}): `{}` -> `{}` was not killed by tests.",
                        mr.mutant.operator, mr.mutant.original, mr.mutant.replacement
                    )
                },
                "locations": [location(prefix, &mr.mutant.file, mr.mutant.line, mr.mutant.column)]
            }));
        }
    }

    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "CodeProof",
                    "version": tool_version,
                    "rules": rules
                }
            },
            "originalUriBaseIds": {
                SRCROOT: { "description": { "text": "The root of the repository" } }
            },
            "results": results
        }]
    });

    Ok(serde_json::to_string_pretty(&sarif)?)
}
