use crate::model::{
    Finding, FindingKind, MutantStatus, MutationSummary, Severity, VerificationReport,
};
use anyhow::Result;
use serde_json::{Value, json};

/// Renders a SARIF 2.1.0 document suitable for GitHub Code Scanning upload.
pub fn render_sarif(report: &VerificationReport) -> Result<String> {
    render_sarif_findings(
        &report.findings,
        report.mutation.as_ref(),
        &report.tool_version,
    )
}

/// Renders SARIF 2.1.0 for a set of findings (and optional mutation results),
/// e.g. from a static `scan` that has no full verification report.
pub fn render_sarif_findings(
    findings: &[Finding],
    mutation: Option<&MutationSummary>,
    tool_version: &str,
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
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": f.file },
                    "region": {
                        "startLine": f.line.max(1),
                        "startColumn": f.column.max(1)
                    }
                }
            }]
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
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": mr.mutant.file },
                        "region": {
                            "startLine": mr.mutant.line.max(1),
                            "startColumn": mr.mutant.column.max(1)
                        }
                    }
                }]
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
