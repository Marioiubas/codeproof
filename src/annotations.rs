//! CI annotations (v0.32): scan findings as GitHub Actions workflow
//! commands (`codeproof scan --format github`) or as a GitLab Code Quality
//! report (`--format gitlab`).
//!
//! Repository text ends up in these outputs. GitHub workflow commands are
//! escaped as the runner expects (`%`, CR and LF in messages; also `:` and
//! `,` in properties), so a crafted message cannot inject a second command
//! such as `::add-mask::` or `::set-output::`.

use crate::model::{Finding, Severity};
use serde_json::{Value, json};

fn escape_data(s: &str) -> String {
    let s = s
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    // Colour codes would be stripped later, leaving another file's name.
    crate::term::sanitize(&s)
}

fn escape_property(s: &str) -> String {
    escape_data(s).replace(':', "%3A").replace(',', "%2C")
}

fn github_level(s: Severity) -> &'static str {
    match s {
        Severity::Critical | Severity::High => "error",
        Severity::Medium => "warning",
        Severity::Low => "notice",
    }
}

/// One workflow command per finding, plus one per file not analysed.
pub fn github(findings: &[Finding], unanalyzed: &[(String, String)]) -> String {
    let mut out = String::new();
    for f in findings {
        out.push_str(&format!(
            "::{} file={},line={},col={},title={}::{}\n",
            github_level(f.severity),
            escape_property(&f.file),
            f.line.max(1),
            f.column.max(1),
            escape_property(&format!("{} {}", f.kind.rule_id(), f.kind.label())),
            escape_data(&f.message)
        ));
    }
    for (path, why) in unanalyzed {
        out.push_str(&format!(
            "::warning file={},title={}::{}\n",
            escape_property(path),
            escape_property("CodeProof: not analysed"),
            escape_data(why)
        ));
    }
    out
}

fn gitlab_severity(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "critical",
        Severity::High => "major",
        Severity::Medium => "minor",
        Severity::Low => "info",
    }
}

/// A GitLab Code Quality report (a JSON array). Fingerprints are stable
/// across runs: rule, file, symbol and message, not the line number, so a
/// finding that moves is not reported as new.
pub fn gitlab(findings: &[Finding], unanalyzed: &[(String, String)]) -> Value {
    let fp = |parts: &[&str]| {
        crate::accept::evidence::sha256_hex(parts.join("\0").as_bytes())[..32].to_string()
    };
    let mut issues: Vec<Value> = findings
        .iter()
        .map(|f| {
            json!({
                "description": format!("{}: {}", f.kind.rule_id(), f.message),
                "check_name": f.kind.rule_id(),
                "fingerprint": fp(&[f.kind.rule_id(), &f.file, &f.symbol, &f.message]),
                "severity": gitlab_severity(f.severity),
                "location": {"path": f.file, "lines": {"begin": f.line.max(1)}},
            })
        })
        .collect();
    for (path, why) in unanalyzed {
        issues.push(json!({
            "description": format!("not analysed: {why}"),
            "check_name": "CP100",
            "fingerprint": fp(&["unanalysed", path]),
            "severity": "major",
            "location": {"path": path, "lines": {"begin": 1}},
        }));
    }
    Value::Array(issues)
}
