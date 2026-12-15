use crate::model::{
    Finding, FindingKind, MutantStatus, MutationSummary, Severity, VerificationReport,
};
use anyhow::Result;
use serde_json::{Value, json};

/// The base every result URI is relative to: the repository root.
pub const SRCROOT: &str = "%SRCROOT%";

/// Renders a SARIF 2.1.0 document suitable for GitHub Code Scanning upload.
pub fn render_sarif(report: &VerificationReport) -> Result<String> {
    let prefix = repo_prefix(std::path::Path::new(&report.root_path));
    render_sarif_findings_at(
        &report.findings,
        report.mutation.as_ref(),
        &report.tool_version,
        &prefix,
    )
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
    let (Ok(top), Ok(root)) = (top.canonicalize(), project_root.canonicalize()) else {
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
    let rules = vec![
        rule_def(FindingKind::PlaceholderImpl),
        rule_def(FindingKind::SkippedTest),
        rule_def(FindingKind::AssertionlessTest),
        rule_def(FindingKind::TautologicalAssertion),
        rule_def(FindingKind::SwallowedError),
        rule_def(FindingKind::MockedProduction),
        rule_def(FindingKind::HardcodedSecret),
        rule_def(FindingKind::ExcessiveMocking),
        rule_def(FindingKind::DisconnectedAssertion),
        rule_def(FindingKind::RequirementCodeNeverExecuted),
        rule_def(FindingKind::CriticalBranchNotExercised),
        rule_def(FindingKind::IgnoredProductionReturn),
        rule_def(FindingKind::CriticalBehaviorHiddenBehindMocks),
        rule_def(FindingKind::StaleRequirementEvidence),
        rule_def(FindingKind::WeakOracle),
        json!({
            "id": "CP100",
            "name": "UnanalysedFile",
            "shortDescription": { "text": "File could not be analysed" },
            "help": {
                "text": "The file's syntax tree is too deep to walk safely; its findings are unknown. Split or simplify it."
            },
            "defaultConfiguration": { "level": "error" }
        }),
        json!({
            "id": "CP101",
            "name": "SurvivingMutant",
            "shortDescription": { "text": "Surviving code mutant indicates missing test assertion" },
            "fullDescription": {
                "text": "An AST-guided mutation in production code was not detected by the test suite."
            },
            "help": {
                "text": "Add a unit or boundary test that fails when this operator or literal is mutated."
            },
            "defaultConfiguration": { "level": "warning" }
        }),
    ];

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

fn rule_def(kind: FindingKind) -> Value {
    json!({
        "id": kind.rule_id(),
        "name": kind.slug(),
        "shortDescription": { "text": kind.label() },
        "help": { "text": kind.remediation() }
    })
}
