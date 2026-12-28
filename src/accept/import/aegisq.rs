//! Imports AegisQ output (cryptographic inventory and post-quantum readiness)
//! as acceptance evidence.
//!
//! AegisQ JSON carries `"schema_version": "1"` (a missing version is read as
//! 1, as AegisQ does); another major version is refused. Unknown fields are
//! ignored. Mapping rules:
//!
//! - Scan findings are inventory, not verdicts: every scan check is `info`,
//!   and release policies gate on counts (`aegisq.scan.priority.critical`,
//!   `metric = "count"`, `max = 0`). Every priority and status gets a check,
//!   with 0 when absent, so such a rule never goes unresolved for lack of a
//!   check. Counts come from `findings[]`, not from `summary`.
//! - Only AegisQ's own gates produce `fail`: a policy check that did not
//!   pass, a failed known-answer test or size check.
//! - A scan with warnings, skipped files, no files scanned or a summary that
//!   disagrees with the findings is `inconclusive`, and its counts are
//!   withheld: a partial inventory cannot show that something is absent.
//!   So is a document with a count that is no number of zero or more: read
//!   as 0, `"skipped_too_large": "3"` made a complete scan (1.0.0-rc.7).
//!   So is a document whose `coverage` object says anything but "complete"
//!   ([`coverage_gaps`]); AegisQ's own gate outcome and exit status never
//!   make up for it. A path excluded on purpose does not make the scan
//!   partial, but it is listed in the report as not analysed.
//!   A bench in which everything was skipped is inconclusive: skip is not
//!   pass. A fuzzy diff (`best_effort`) is inconclusive.
//! - Nothing here is `statistical`: AegisQ's exposure probability comes from
//!   an assumed curve, not from sampling.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const PRIORITIES: [&str; 5] = ["critical", "high", "medium", "low", "info"];
pub const STATUSES: [&str; 6] = [
    "classically-broken",
    "quantum-vulnerable",
    "reduced-margin",
    "hybrid",
    "quantum-resistant",
    "unknown",
];
const CHANGES: [&str; 7] = [
    "new",
    "worsened",
    "unsuppressed",
    "suppressed",
    "improved",
    "resolved",
    "unchanged",
];

fn priority_rank(p: &str) -> Option<usize> {
    // critical = 4 … info = 0
    PRIORITIES.iter().position(|x| *x == p).map(|i| 4 - i)
}

/// Which scan findings get their own check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum PerFinding {
    None,
    /// Priority low or above, and every private key
    #[default]
    Actionable,
    All,
}

#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    pub per_finding: PerFinding,
    /// Results older than this many days are inconclusive.
    pub max_age_days: Option<u64>,
    /// Treat `stats.syntax_fallbacks > 0` as partial coverage.
    pub strict: bool,
    /// The full id of the commit the scanned tree was at. AegisQ does not
    /// record it, so this is the word of whoever runs the import.
    pub commit: Option<String>,
}

/// Whether a source of this kind ([`SourceRef::kind`]) describes the code of
/// one commit. A live probe describes a running service, and a bench the
/// AegisQ build itself.
pub fn is_about_code(source_kind: &str) -> bool {
    matches!(
        source_kind,
        "aegisq-scan" | "aegisq-policy-check" | "aegisq-diff"
    )
}

/// The kind of AegisQ document, by content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Scan,
    Probe,
    PolicyCheck,
    BenchKat,
    BenchSizes,
    Diff,
}

pub fn detect(v: &Value) -> Result<DocKind> {
    let fmt = v.get("format").and_then(Value::as_str).unwrap_or("");
    let is_aegisq = v.get("tool").and_then(Value::as_str) == Some("aegisq");
    if fmt == "aegisq-bench-kat/1" {
        return Ok(DocKind::BenchKat);
    }
    if fmt == "aegisq-bench-sizes/1" {
        return Ok(DocKind::BenchSizes);
    }
    if v.get("bomFormat").is_some() {
        bail!("CycloneDX CBOMs are not imported: run `aegisq scan --format json` and import that");
    }
    if v.get("runs").is_some() {
        bail!("SARIF is not imported (it has no scan-health data): import AegisQ JSON instead");
    }
    if !is_aegisq {
        bail!("not an AegisQ document (no \"tool\": \"aegisq\")");
    }
    if fmt == "aegisq-policy-check" {
        return Ok(DocKind::PolicyCheck);
    }
    if v.get("before").is_some() && v.get("after").is_some() {
        return Ok(DocKind::Diff);
    }
    if v.get("findings").is_some() {
        return Ok(
            if v.get("live_probe").and_then(Value::as_bool) == Some(true) {
                DocKind::Probe
            } else {
                DocKind::Scan
            },
        );
    }
    bail!("unrecognised AegisQ document")
}

fn check_schema_version(v: &Value) -> Result<()> {
    match v.get("schema_version") {
        None => Ok(()),
        Some(Value::String(s)) if s == "1" => Ok(()),
        Some(other) => bail!(
            "AegisQ schema_version {other} is not supported (this importer reads major version 1)"
        ),
    }
}

fn s<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path).and_then(Value::as_str)
}

fn n(v: &Value, path: &str) -> f64 {
    v.pointer(path).and_then(Value::as_f64).unwrap_or(0.0)
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// How many entries of a list from the document are copied into the report.
const LISTED: usize = 10;

/// Why the `coverage` object at `at` (AegisQ 1.1: what the scan did and did
/// not analyse) shows an incomplete scan. Empty when it is complete for its
/// declared scope, or when there is no such object: AegisQ 1.0 and probes
/// say nothing about their gaps, so absence is reported as a limitation, not
/// read as complete.
///
/// Only `complete: true` with no recorded failure counts as complete. The
/// field is not in a released AegisQ yet, so an unknown shape is a gap too.
/// `coverage.gate` is deliberately not read: `--allow-incomplete` changes
/// what AegisQ exits with, not what it analysed.
fn coverage_gaps(v: &Value, at: &str) -> Vec<String> {
    let Some(c) = v.pointer(at).filter(|c| !c.is_null()) else {
        return Vec::new();
    };
    if !c.is_object() {
        return vec!["AegisQ's coverage record is not an object".into()];
    }
    let mut gaps = Vec::new();
    match c.get("complete") {
        Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => {
            gaps.push("AegisQ reports that its coverage is incomplete".into());
        }
        _ => gaps.push("AegisQ's coverage record does not say whether the scan is complete".into()),
    }
    match c.get("evidence_status") {
        None | Some(Value::Null) => {}
        Some(Value::String(st)) if st == "complete-for-declared-scope" => {}
        Some(st) => gaps.push(format!(
            "AegisQ's coverage evidence status is {}",
            st.as_str().map_or_else(|| st.to_string(), String::from)
        )),
    }
    match c.get("coverage_failures") {
        None | Some(Value::Null) => {}
        Some(Value::Array(fs)) => {
            for f in fs.iter().take(LISTED) {
                gaps.push(format!("not covered: {}", describe_gap(f)));
            }
            if fs.len() > LISTED {
                gaps.push(format!(
                    "and {} more coverage failure(s)",
                    fs.len() - LISTED
                ));
            }
        }
        Some(_) => gaps.push("AegisQ's coverage_failures is not a list".into()),
    }
    gaps
}

/// One `{kind, count, detail, declared_by}` entry as text.
fn describe_gap(f: &Value) -> String {
    let mut t = s(f, "/kind").unwrap_or("unspecified").to_string();
    if let Some(c) = f.get("count").and_then(Value::as_u64) {
        t.push_str(&format!(" ({c})"));
    }
    if let Some(d) = s(f, "/detail").filter(|d| !d.trim().is_empty()) {
        t.push_str(&format!(": {d}"));
    }
    if let Some(d) = s(f, "/declared_by").filter(|d| !d.trim().is_empty()) {
        t.push_str(&format!(" [declared by {d}]"));
    }
    t
}

/// Records what the scan was measured against, so a path left out with
/// `--exclude` shows in the acceptance report. Returns the check and the
/// limitations to add.
fn record_scope(v: &Value, mut summary: Check) -> (Check, Vec<String>) {
    let Some(c) = v.get("coverage").filter(|c| c.is_object()) else {
        return (
            summary.attr("coverage", "not-reported"),
            vec!["the AegisQ document does not report its coverage, so it does not say what it left unanalysed".into()],
        );
    };
    summary = summary.attr(
        "coverage",
        if coverage_gaps(v, "/coverage").is_empty() {
            "complete-for-declared-scope"
        } else {
            "incomplete"
        },
    );
    if let Some(x) = c
        .pointer("/scope/exclude")
        .and_then(Value::as_array)
        .filter(|x| !x.is_empty())
    {
        let x: Vec<String> = x
            .iter()
            .map(|p| p.as_str().map_or_else(|| p.to_string(), String::from))
            .collect();
        summary = summary.attr("coverage_scope_exclude", x.join(", "));
    }
    if let Some(b) = c
        .pointer("/scope/include_vendored")
        .and_then(Value::as_bool)
    {
        summary = summary.attr("coverage_scope_include_vendored", b.to_string());
    }
    let mut limits = Vec::new();
    if let Some(x) = c
        .get("scope_exclusions")
        .and_then(Value::as_array)
        .filter(|x| !x.is_empty())
    {
        let mut all: Vec<String> = x.iter().take(LISTED).map(describe_gap).collect();
        if x.len() > LISTED {
            all.push(format!("and {} more", x.len() - LISTED));
        }
        let all = all.join("; ");
        limits.push(format!(
            "excluded from the AegisQ scan and so not evidenced: {all}"
        ));
        summary = summary.attr("coverage_scope_exclusions", all);
    }
    (summary, limits)
}

/// The counts this importer reads that are there and are none: `"3"`, `[…]`
/// or `-1`. Read as 0, `skipped_too_large: "3"` was a complete scan
/// (1.0.0-rc.6 audit). Fields it does not read are not looked at.
fn unreadable_counts(v: &Value) -> Vec<String> {
    let mut fields: Vec<(String, &[&str])> = vec![
        (
            "/stats".into(),
            &[
                "skipped_too_large",
                "files_scanned",
                "files_seen",
                "skipped_binary",
                "syntax_fallbacks",
            ],
        ),
        ("/totals".into(), &["pass", "fail", "skip"]),
        ("/counts".into(), &CHANGES),
    ];
    for of in ["", "/before", "/after"] {
        fields.push((
            format!("{of}/summary"),
            &[
                "total",
                "action_required",
                "pq_safe",
                "suppressed",
                "violations",
                "pending",
                "waived",
            ],
        ));
        for by in ["by_severity", "by_priority"] {
            fields.push((format!("{of}/summary/{by}"), &PRIORITIES));
        }
    }
    let mut out = Vec::new();
    for (object, counts) in fields {
        let shown = object[1..].replace('/', ".");
        let o = match v.pointer(&object) {
            None | Some(Value::Null) => continue,
            Some(Value::Object(o)) => o,
            Some(_) => {
                out.push(format!(
                    "`{shown}` is not an object, so its counts are not known"
                ));
                continue;
            }
        };
        for k in counts {
            let ok = match o.get(*k) {
                None | Some(Value::Null) => true,
                Some(c) => c.as_f64().is_some_and(|c| c >= 0.0),
            };
            if !ok {
                out.push(format!("`{shown}.{k}` is not a count"));
            }
        }
    }
    out
}

/// Withdraws what a policy check or diff made from an incomplete scan cannot
/// show: a PASS or a count of nothing. Violations that were found stand.
fn withhold_for_gaps(r: &mut AcceptanceReport, why: &str, gaps: &[String]) {
    if gaps.is_empty() {
        return;
    }
    for c in &mut r.checks {
        if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
            c.verdict = CheckVerdict::Inconclusive;
            c.measurements.clear();
            c.reasons.push(format!("{why}; counts withheld"));
            c.reasons.extend(gaps.iter().cloned());
        }
    }
}

/// Reasons the document is too old, or of unknown age, to rely on. With a
/// maximum age, a missing or unparsable date is of unknown age: it cannot
/// be shown to be fresh, so it is not (v1.0.0-rc.1). `generated` may be an
/// RFC 3339 timestamp or a plain date (taken as midnight UTC).
fn staleness(generated: Option<&str>, max_age_days: Option<u64>) -> Option<String> {
    let max = max_age_days?;
    let Some(g) = generated.map(str::trim).filter(|g| !g.is_empty()) else {
        return Some(format!(
            "age unknown: the document states no date, so it cannot be shown to be at most {max} day(s) old"
        ));
    };
    if g == "1970-01-01T00:00:00Z" || g == "1970-01-01" {
        return Some(
            "generated with --reproducible and no SOURCE_DATE_EPOCH: its age is unknown".into(),
        );
    }
    let ts = g.parse::<Timestamp>().ok().or_else(|| {
        g.parse::<jiff::civil::Date>()
            .ok()
            .and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok())
            .map(|z| z.timestamp())
    });
    let Some(ts) = ts else {
        return Some(format!(
            "age unknown: its date {g:?} is not an RFC 3339 timestamp or a date"
        ));
    };
    let age = Timestamp::now().duration_since(ts).as_secs();
    // A day of leeway: clocks differ, and a plain date may already be the
    // next one where the document was made.
    if age < -86_400 {
        return Some(format!(
            "age unknown: its date {g:?} is in the future, so it cannot be shown to be at most {max} day(s) old"
        ));
    }
    let age_days = age / 86_400;
    (age_days > max as i64).then(|| format!("generated {age_days} day(s) ago, older than {max}"))
}

/// Imports one AegisQ JSON file.
pub fn import(path: &Path, opts: &ImportOptions) -> Result<AcceptanceReport> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let v = crate::schemas::foreign_json(&bytes)
        .with_context(|| format!("{} is not JSON that can be read", path.display()))?;
    let kind = detect(&v)?;
    check_schema_version(&v)?;
    let mut report = match kind {
        DocKind::Scan | DocKind::Probe => scan(&v, kind == DocKind::Probe, opts),
        DocKind::PolicyCheck => policy_check(&v, opts),
        DocKind::BenchKat => bench_kat(&v),
        DocKind::BenchSizes => bench_sizes(&v),
        DocKind::Diff => diff(&v),
    };
    // A policy check or diff may carry the coverage of the scans behind it.
    let behind: &[&str] = match kind {
        DocKind::PolicyCheck => &["/coverage", "/report/coverage"],
        DocKind::Diff => &["/coverage", "/before/coverage", "/after/coverage"],
        _ => &[],
    };
    let gaps: Vec<String> = behind.iter().flat_map(|at| coverage_gaps(&v, at)).collect();
    withhold_for_gaps(&mut report, "made from an incomplete AegisQ scan", &gaps);
    if !matches!(kind, DocKind::Scan | DocKind::Probe) {
        withhold_for_gaps(
            &mut report,
            "the document has counts that cannot be read",
            &unreadable_counts(&v),
        );
    }
    // These two carry no check of their age elsewhere.
    let dated: &[&str] = match kind {
        DocKind::Diff => &["/after/generated", "/generated"],
        DocKind::BenchKat | DocKind::BenchSizes => &["/generated", "/timestamp"],
        _ => &[],
    };
    if !dated.is_empty()
        && let Some(why) = staleness(dated.iter().find_map(|at| s(&v, at)), opts.max_age_days)
    {
        for c in &mut report.checks {
            if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
                c.verdict = CheckVerdict::Inconclusive;
                c.reasons.push(why.clone());
            }
        }
        report.refresh_verdict();
    }
    let label = match kind {
        DocKind::Scan => "scan",
        DocKind::Probe => "probe",
        DocKind::PolicyCheck => "policy-check",
        DocKind::BenchKat => "bench-kat",
        DocKind::BenchSizes => "bench-sizes",
        DocKind::Diff => "diff",
    };
    let source_kind = format!("aegisq-{label}");
    if let Some(c) = &opts.commit {
        if !crate::accept::gate::is_commit_id(c) {
            bail!("--commit takes a full commit id (`git rev-parse HEAD`), not {c:?}");
        }
        if !is_about_code(&source_kind) {
            bail!(
                "--commit applies to a scan, policy check or diff: a {label} is not about a commit"
            );
        }
        let c = c.to_ascii_lowercase();
        report.limitations.push(format!(
            "commit {c} was stated when the report was imported: AegisQ does not record which commit it scanned"
        ));
        report.subject.version = Some(c);
    }
    report.sources.push(SourceRef {
        kind: source_kind,
        path: path.to_string_lossy().into_owned(),
        digest: format!("sha256:{}", sha256_hex(&bytes)),
    });
    report.refresh_verdict();
    Ok(report)
}

fn subject(name: &str, infra: bool) -> Subject {
    Subject {
        kind: if infra {
            SubjectKind::Infrastructure
        } else {
            SubjectKind::Software
        },
        name: if name.trim().is_empty() {
            "unknown".into()
        } else {
            name.into()
        },
        version: None,
        digest: None,
    }
}

/// Whether AegisQ suppressed the finding: `suppressed` is then the reason.
fn is_suppressed(f: &Value) -> bool {
    match f.get("suppressed") {
        Some(Value::String(why)) => !why.trim().is_empty(),
        Some(Value::Bool(b)) => *b,
        // In a form not known, the finding counts.
        _ => false,
    }
}

/// Where the summary of a scan says something else than its findings, whose
/// number may be the same. Only what no way of counting explains: with or
/// without the suppressed ones, and whatever AegisQ takes for an action.
fn summary_contradicts(v: &Value, open: &BTreeMap<&str, usize>, findings: &[Value]) -> Vec<String> {
    let count = |at: &str| v.pointer(at).and_then(Value::as_f64);
    let mut out = Vec::new();
    for p in PRIORITIES {
        let is = |f: &&Value| s(f, "/assessment/priority") == Some(p);
        let all = findings.iter().filter(is).count();
        if let Some(said) = count(&format!("/summary/by_priority/{p}"))
            && said != open[p] as f64
            && said != all as f64
        {
            out.push(format!(
                "AegisQ's summary counts {said} finding(s) of priority {p}, and the document lists {all}"
            ));
        }
    }
    let urgent = open["critical"] + open["high"];
    match count("/summary/action_required") {
        Some(said) if said > findings.len() as f64 => out.push(format!(
            "AegisQ's summary says that {said} finding(s) require action, and the document lists {}",
            findings.len()
        )),
        Some(0.0) if urgent > 0 => out.push(format!(
            "AegisQ's summary says that nothing requires action, and the document lists {urgent} finding(s) of priority high or critical"
        )),
        _ => {}
    }
    out
}

fn scan(v: &Value, probe: bool, opts: &ImportOptions) -> AcceptanceReport {
    let prefix = if probe { "aegisq.probe" } else { "aegisq.scan" };
    let kind = if probe {
        EvidenceKind::Observed
    } else {
        EvidenceKind::Static
    };
    let empty = vec![];
    let findings = v
        .get("findings")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let text = |w: &Value| w.as_str().map_or_else(|| w.to_string(), String::from);
    let warnings: Vec<String> = match v.get("warnings") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(text).collect(),
        // In a shape this importer does not know, but not nothing.
        Some(other) => vec![text(other)],
    };

    // Counts from findings[]; suppressed findings stay out of the gates,
    // except private keys, which AegisQ never lets anyone suppress.
    let mut by_priority: BTreeMap<&str, usize> = PRIORITIES.iter().map(|p| (*p, 0)).collect();
    let mut by_status: BTreeMap<&str, usize> = STATUSES.iter().map(|p| (*p, 0)).collect();
    let mut by_asset: BTreeMap<String, usize> = BTreeMap::new();
    let mut suppressed = 0usize;
    // Findings that would be in no count, by what this importer cannot read.
    let mut unplaced: BTreeMap<String, usize> = BTreeMap::new();
    let mut private_keys = Vec::new();
    for f in findings {
        let is_private_key = s(f, "/asset/type") == Some("key-material")
            && s(f, "/asset/kind") == Some("private-key");
        if is_private_key {
            private_keys.push(format!(
                "{}:{}",
                s(f, "/location/path").unwrap_or("?"),
                f.pointer("/location/line")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            ));
        }
        if is_suppressed(f) {
            suppressed += 1;
            continue;
        }
        let mut unread = |field: &str| {
            let has = f.pointer(&format!("/assessment/{field}"));
            let has = has.map_or_else(|| "none".to_string(), Value::to_string);
            *unplaced.entry(format!("{field} {has}")).or_default() += 1;
        };
        match s(f, "/assessment/priority").and_then(|p| by_priority.get_mut(p)) {
            Some(c) => *c += 1,
            None => unread("priority"),
        }
        let st = match s(f, "/assessment/status") {
            Some("hybrid-pq") => Some("hybrid"),
            other => other,
        };
        match st.and_then(|st| by_status.get_mut(st)) {
            Some(c) => *c += 1,
            None => unread("status"),
        }
        if let Some(a) = s(f, "/asset/type") {
            *by_asset.entry(a.to_string()).or_default() += 1;
        }
    }

    // Coverage problems make the inventory partial.
    let mut partial = Vec::new();
    if !warnings.is_empty() {
        partial.push(format!("AegisQ reported {} warning(s)", warnings.len()));
    }
    if !v.get("findings").is_some_and(Value::is_array) {
        partial.push("`findings` is not a list".into());
    }
    for (what, count) in unplaced.iter().take(LISTED) {
        partial.push(format!(
            "{count} finding(s) have {what}, which this importer does not know"
        ));
    }
    if n(v, "/stats/skipped_too_large") > 0.0 {
        partial.push(format!(
            "{} file(s) were skipped as too large",
            n(v, "/stats/skipped_too_large")
        ));
    }
    if !probe && n(v, "/stats/files_scanned") == 0.0 {
        partial.push("no files were scanned".into());
    }
    if opts.strict && n(v, "/stats/syntax_fallbacks") > 0.0 {
        partial.push(format!(
            "{} file(s) fell back from syntax analysis",
            n(v, "/stats/syntax_fallbacks")
        ));
    }
    if let Some(total) = v.pointer("/summary/total").and_then(Value::as_f64)
        && total != (findings.len() - suppressed) as f64
    {
        partial.push(format!(
            "summary.total {total} does not match the {} findings",
            findings.len()
        ));
    }
    partial.extend(unreadable_counts(v));
    partial.extend(coverage_gaps(v, "/coverage"));
    if let Some(stale) = staleness(s(v, "/generated"), opts.max_age_days) {
        partial.push(stale);
    }

    let mut summary = Check::new(
        format!("{prefix}.summary"),
        format!(
            "AegisQ {} inventory of {}",
            if probe { "probe" } else { "scan" },
            s(v, "/subject").unwrap_or("?")
        ),
        kind,
    )
    .attr("aegisq_version", s(v, "/version").unwrap_or("").to_string())
    .attr("generated", s(v, "/generated").unwrap_or("").to_string())
    .attr(
        "crqc_cdf_illustrative",
        v.pointer("/assumptions/crqc_cdf_is_illustrative_default")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .to_string(),
    );
    if let Some(p) = s(v, "/policy_source") {
        summary = summary.attr("policy_source", p.to_string());
    }
    for w in warnings.iter().take(10) {
        summary = summary.reason(format!("warning: {w}"));
    }
    for why in summary_contradicts(v, &by_priority, findings) {
        let mark = crate::limitations::MARK;
        summary = summary.reason(format!(
            "{mark}{why}; the counts here are those of the findings"
        ));
    }
    let (mut summary, coverage_limits) = record_scope(v, summary);
    let mut checks = Vec::new();
    if partial.is_empty() {
        summary = summary
            .measure("total", (findings.len() - suppressed) as f64)
            .measure("suppressed", suppressed as f64)
            .measure("action_required", n(v, "/summary/action_required"))
            .measure("pq_safe", n(v, "/summary/pq_safe"))
            .measure("files_scanned", n(v, "/stats/files_scanned"))
            .measure("files_seen", n(v, "/stats/files_seen"))
            .measure("skipped_binary", n(v, "/stats/skipped_binary"))
            .measure("syntax_fallbacks", n(v, "/stats/syntax_fallbacks"))
            .measure("warnings", 0.0);
        for (p, c) in &by_priority {
            summary = summary.measure(format!("priority.{p}"), *c as f64);
        }
        for (st, c) in &by_status {
            summary = summary.measure(format!("status.{st}"), *c as f64);
        }
        for (a, c) in &by_asset {
            summary = summary.measure(format!("asset.{a}"), *c as f64);
        }
        checks.push(summary.verdict(CheckVerdict::Info));

        let mut at_or_above = 0usize;
        for p in PRIORITIES {
            let c = by_priority[p];
            at_or_above += c;
            checks.push(
                Check::new(
                    format!("{prefix}.priority.{p}"),
                    format!("Findings at priority {p}"),
                    kind,
                )
                .verdict(CheckVerdict::Info)
                .measure("count", c as f64)
                .measure("count_at_or_above", at_or_above as f64),
            );
        }
        for st in STATUSES {
            checks.push(
                Check::new(
                    format!("{prefix}.status.{st}"),
                    format!("Findings with quantum status {st}"),
                    kind,
                )
                .verdict(CheckVerdict::Info)
                .measure("count", by_status[st] as f64),
            );
        }
        let mut pk = Check::new(
            format!("{prefix}.private_keys"),
            "Private keys found (never suppressible)",
            kind,
        )
        .verdict(CheckVerdict::Info)
        .measure("count", private_keys.len() as f64);
        pk.evidence = private_keys.clone();
        checks.push(pk);
    } else {
        // Withhold the counts: a rule like `max = 0` must not pass on a
        // partial inventory.
        for r in &partial {
            summary = summary.reason(r.clone());
        }
        checks.push(summary.verdict(CheckVerdict::Inconclusive));
        for p in PRIORITIES {
            checks.push(
                Check::new(
                    format!("{prefix}.priority.{p}"),
                    format!("Findings at priority {p}"),
                    kind,
                )
                .verdict(CheckVerdict::Inconclusive)
                .reason("inventory is partial; count withheld"),
            );
        }
        for st in STATUSES {
            checks.push(
                Check::new(
                    format!("{prefix}.status.{st}"),
                    format!("Findings with quantum status {st}"),
                    kind,
                )
                .verdict(CheckVerdict::Inconclusive)
                .reason("inventory is partial; count withheld"),
            );
        }
        let mut pk = Check::new(
            format!("{prefix}.private_keys"),
            "Private keys found (never suppressible)",
            kind,
        )
        .verdict(CheckVerdict::Inconclusive)
        .reason("inventory is partial; count withheld");
        // Keys that were found are still evidence.
        pk.evidence = private_keys;
        checks.push(pk);
    }

    for f in findings {
        let priority = s(f, "/assessment/priority").unwrap_or("info");
        let is_private_key = s(f, "/asset/kind") == Some("private-key");
        let include = match opts.per_finding {
            PerFinding::None => false,
            PerFinding::All => true,
            PerFinding::Actionable => {
                is_private_key || priority_rank(priority).is_some_and(|r| r >= 1)
            }
        };
        let Some(fp) = s(f, "/fingerprint").filter(|x| !x.is_empty()) else {
            continue;
        };
        if !include {
            continue;
        }
        let asset_name = s(f, "/algorithm/name")
            .or_else(|| s(f, "/asset/protocol"))
            .or_else(|| s(f, "/asset/name"))
            .or_else(|| s(f, "/asset/subject"))
            .or_else(|| s(f, "/asset/format"))
            .unwrap_or("?");
        let mut c = Check::new(
            format!("{prefix}.finding.{fp}"),
            format!(
                "{} {} ({})",
                s(f, "/asset/type").unwrap_or("?"),
                asset_name,
                s(f, "/assessment/status").unwrap_or("?")
            ),
            kind,
        )
        .verdict(CheckVerdict::Info)
        .measure("score", n(f, "/assessment/score"))
        .measure("priority_rank", priority_rank(priority).unwrap_or(0) as f64)
        .measure("nist_quantum_level", n(f, "/algorithm/nist_quantum_level"))
        .measure("suppressed", f64::from(u8::from(is_suppressed(f))))
        .measure(
            "fallback",
            f64::from(u8::from(
                f.get("fallback").and_then(Value::as_bool) == Some(true),
            )),
        )
        .attr("priority", priority.to_string())
        .attr(
            "status",
            s(f, "/assessment/status").unwrap_or("").to_string(),
        )
        .attr("usage", s(f, "/usage").unwrap_or("").to_string())
        .attr("asset_type", s(f, "/asset/type").unwrap_or("").to_string())
        .attr("asset_name", asset_name.to_string())
        .attr("detector", s(f, "/detector").unwrap_or("").to_string())
        .attr("confidence", s(f, "/confidence").unwrap_or("").to_string());
        if let Some(b) = f
            .pointer("/algorithm/classical_bits")
            .and_then(Value::as_f64)
        {
            c = c.measure("classical_bits", b);
        }
        if let Some(e) = f.pointer("/assessment/exposure").filter(|e| !e.is_null()) {
            c = c
                .measure("exposure_probability", n(e, "/probability"))
                .measure("exposure_horizon_years", n(e, "/horizon_years"));
        }
        if let Some(y) = f.pointer("/asset/remaining_years").and_then(Value::as_f64) {
            c = c.measure("remaining_years", y);
        }
        if let Some(sc) = s(f, "/assessment/scope") {
            c = c.attr("scope", sc.to_string());
        }
        if let Some(r) = s(f, "/suppressed") {
            c = c.attr("suppression_reason", r.to_string());
        }
        c.evidence = vec![format!(
            "{}:{}",
            s(f, "/location/path").unwrap_or("?"),
            f.pointer("/location/line")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        )];
        for k in ["/assessment/rationale", "/assessment/recommendation"] {
            if let Some(t) = s(f, k) {
                c = c.reason(t.to_string());
            }
        }
        checks.push(c);
    }

    let mut r = AcceptanceReport::new(subject(s(v, "/subject").unwrap_or(""), probe), checks);
    r.limitations.push(
        "AegisQ's inventory covers the cryptography its detectors recognise in the scanned files; absence from it is not proof of absence".into(),
    );
    r.limitations.extend(coverage_limits);
    if v.pointer("/assumptions/crqc_cdf_is_illustrative_default")
        .and_then(Value::as_bool)
        == Some(true)
    {
        r.limitations.push(
            "exposure probabilities and priorities rest on AegisQ's illustrative default CRQC curve, not an organisational estimate".into(),
        );
    }
    r
}

fn policy_check(v: &Value, opts: &ImportOptions) -> AcceptanceReport {
    let fail_on = s(v, "/fail_on");
    let fail_rank = fail_on.and_then(priority_rank).unwrap_or(0);
    let passed = v.get("passed").and_then(Value::as_bool);
    let empty = vec![];
    let entries = v.get("entries").and_then(Value::as_array).unwrap_or(&empty);
    let rules = v
        .pointer("/policy/rules")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let policy_name = s(v, "/policy/name").unwrap_or("");

    let mut overall = Check::new(
        "aegisq.policy",
        format!(
            "AegisQ policy check{}",
            if policy_name.is_empty() {
                String::new()
            } else {
                format!(" ({policy_name})")
            }
        ),
        EvidenceKind::Static,
    )
    .attr("policy_name", policy_name.to_string())
    .attr(
        "policy_sha256",
        s(v, "/policy/sha256").unwrap_or("").to_string(),
    )
    .attr(
        "policy_path",
        s(v, "/policy/path").unwrap_or("").to_string(),
    )
    .attr("as_of", s(v, "/as_of").unwrap_or("").to_string())
    .attr("fail_on", fail_on.unwrap_or("any").to_string())
    .attr(
        "report_subject",
        s(v, "/report/subject").unwrap_or("").to_string(),
    )
    .attr(
        "report_generated",
        s(v, "/report/generated").unwrap_or("").to_string(),
    )
    .attr("aegisq_version", s(v, "/version").unwrap_or("").to_string());
    if policy_name.contains("UNREVIEWED") {
        overall = overall.attr("policy_unreviewed", "true");
    }

    // The day the policy was applied, and the scan it was applied to: a
    // fresh check of an old scan says nothing about today's code.
    let stale = staleness(s(v, "/as_of"), opts.max_age_days).or_else(|| {
        staleness(s(v, "/report/generated"), opts.max_age_days)
            .map(|why| format!("the scan it judges: {why}"))
    });
    match (passed, &stale) {
        (_, Some(why)) => {
            overall = overall
                .reason(format!("policy check is stale: {why}"))
                .verdict(CheckVerdict::Inconclusive);
        }
        (None, _) => {
            overall = overall
                .reason("the document has no `passed` field")
                .verdict(CheckVerdict::Inconclusive);
        }
        (Some(p), None) => {
            overall = overall
                .measure("violations", n(v, "/summary/violations"))
                .measure("pending", n(v, "/summary/pending"))
                .measure("waived", n(v, "/summary/waived"))
                .measure("suppressed", n(v, "/summary/suppressed"))
                .measure("rules", rules.len() as f64);
            for sev in PRIORITIES {
                overall = overall.measure(
                    format!("violations.{sev}"),
                    n(v, &format!("/summary/by_severity/{sev}")),
                );
            }
            overall = overall.verdict(if p {
                CheckVerdict::Pass
            } else {
                CheckVerdict::Fail
            });
        }
    }
    let mut checks = vec![overall];

    // Per deny rule (plus the built-in private-key rule).
    let mut deny_ids: Vec<String> = rules
        .iter()
        .filter(|r| s(r, "/action").unwrap_or("deny") == "deny")
        .filter_map(|r| s(r, "/id").map(String::from))
        .collect();
    if !deny_ids.iter().any(|i| i == "aegisq.private-key") {
        deny_ids.push("aegisq.private-key".into());
    }
    for id in &deny_ids {
        let rule = rules.iter().find(|r| s(r, "/id") == Some(id));
        let mine: Vec<&Value> = entries
            .iter()
            .filter(|e| s(e, "/rule_id") == Some(id.as_str()))
            .collect();
        let count = |state: &str| {
            mine.iter()
                .filter(|e| s(e, "/state") == Some(state))
                .count()
        };
        let blocking = mine
            .iter()
            .filter(|e| s(e, "/state") == Some("violation"))
            .filter(|e| {
                // The private-key rule always counts, whatever fail_on says.
                id == "aegisq.private-key"
                    || priority_rank(s(e, "/severity").unwrap_or("info")).unwrap_or(0) >= fail_rank
            })
            .count();
        let violations = count("violation");
        let unclear = mine
            .iter()
            .filter(|e| match s(e, "/state") {
                Some("violation") => {
                    fail_rank > 0 && s(e, "/severity").and_then(priority_rank).is_none()
                }
                Some("pending" | "waived" | "suppressed") => false,
                _ => true,
            })
            .count();
        let mut c = Check::new(
            format!("aegisq.policy.rule.{id}"),
            rule.and_then(|r| s(r, "/description"))
                .unwrap_or("AegisQ policy rule")
                .to_string(),
            EvidenceKind::Static,
        );
        if stale.is_none() {
            c = c
                .measure("violation", violations as f64)
                .measure("pending", count("pending") as f64)
                .measure("waived", count("waived") as f64)
                .measure("suppressed", count("suppressed") as f64);
        }
        if let Some(r) = rule {
            for k in ["severity", "after", "source"] {
                if let Some(x) = s(r, &format!("/{k}")) {
                    c = c.attr(if k == "after" { "deadline" } else { k }, x.to_string());
                }
            }
        }
        for e in mine
            .iter()
            .filter(|e| s(e, "/state") == Some("violation"))
            .take(10)
        {
            c.evidence.push(format!(
                "{}:{}",
                s(e, "/finding/path").unwrap_or("?"),
                e.pointer("/finding/line")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            ));
        }
        let verdict = if stale.is_some() {
            CheckVerdict::Inconclusive
        } else if blocking > 0 {
            c = c.reason(format!("{blocking} violation(s) at or above the gate"));
            CheckVerdict::Fail
        } else if unclear > 0 {
            c = c.reason(format!(
                "{unclear} entry(ies) have a state or severity this importer does not know"
            ));
            CheckVerdict::Inconclusive
        } else if violations > 0 {
            c = c.reason(format!("{violations} violation(s), all below fail_on"));
            CheckVerdict::Info
        } else {
            CheckVerdict::Pass
        };
        let pending = count("pending");
        if stale.is_none() && pending > 0 {
            let when = rule
                .and_then(|r| s(r, "/after"))
                .map(|d| format!("after {d}"))
                .unwrap_or_else(|| "when the rule's deadline passes".into());
            c = c.reason(format!("{pending} match(es) become violations {when}"));
        }
        checks.push(c.verdict(verdict));
    }

    // A document that says it passed and lists, or counts, what should have
    // stopped it.
    let gated = |sev: &str| priority_rank(sev).unwrap_or(0) >= fail_rank;
    let listed = entries
        .iter()
        .filter(|e| s(e, "/state") == Some("violation"))
        .filter(|e| {
            s(e, "/rule_id") == Some("aegisq.private-key")
                || gated(s(e, "/severity").unwrap_or("info"))
        })
        .count();
    let counted: f64 = PRIORITIES
        .iter()
        .filter(|sev| gated(sev))
        .map(|sev| n(v, &format!("/summary/by_severity/{sev}")))
        .sum();
    let contradicted = listed.max(counted as usize);
    let summary = &mut checks[0];
    if summary.verdict == CheckVerdict::Pass && contradicted > 0 {
        summary.verdict = CheckVerdict::Inconclusive;
        summary.reasons.push(format!(
            "`passed` is true, but the document lists {contradicted} violation(s) at or above the gate"
        ));
    }

    for r in rules.iter().filter(|r| s(r, "/action") == Some("waive")) {
        let Some(id) = s(r, "/id") else { continue };
        let applied = entries
            .iter()
            .filter(|e| s(e, "/waived_by") == Some(id))
            .count();
        let expired = match (s(r, "/until"), s(v, "/as_of")) {
            (Some(u), Some(a)) => u < a,
            _ => false,
        };
        let mut c = Check::new(
            format!("aegisq.policy.waiver.{id}"),
            s(r, "/description").unwrap_or("AegisQ waiver").to_string(),
            EvidenceKind::Static,
        )
        .verdict(CheckVerdict::Info)
        .measure("applied", applied as f64)
        .attr("expired", expired.to_string());
        if let Some(u) = s(r, "/until") {
            c = c.attr("until", u.to_string());
        }
        checks.push(c);
    }

    let mut r = AcceptanceReport::new(
        subject(s(v, "/report/subject").unwrap_or(""), false),
        checks,
    );
    if policy_name.contains("UNREVIEWED") {
        r.limitations
            .push("the AegisQ policy is marked UNREVIEWED by its authors".into());
    }
    r
}

fn bench_verdict(pass: f64, fail: f64) -> CheckVerdict {
    if fail > 0.0 {
        CheckVerdict::Fail
    } else if pass == 0.0 {
        CheckVerdict::Inconclusive
    } else {
        CheckVerdict::Pass
    }
}

fn bench_kat(v: &Value) -> AcceptanceReport {
    let (p, f, sk) = (
        n(v, "/totals/pass"),
        n(v, "/totals/fail"),
        n(v, "/totals/skip"),
    );
    let mut overall = Check::new(
        "aegisq.bench.kat",
        "Known-answer tests of post-quantum implementations",
        EvidenceKind::Observed,
    )
    .measure("pass", p)
    .measure("fail", f)
    .measure("skip", sk);
    let ov = bench_verdict(p, f);
    if ov == CheckVerdict::Inconclusive {
        overall = overall.reason("every case was skipped (unsupported): skip is not pass");
    }
    let mut checks = vec![overall.verdict(ov)];
    let mut per: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new();
    for r in v
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let e = per
            .entry(s(r, "/provider").unwrap_or("?").to_string())
            .or_default();
        match s(r, "/verdict") {
            Some("pass") => e.0 += 1.0,
            Some("fail") => e.1 += 1.0,
            _ => e.2 += 1.0,
        }
    }
    for (prov, (p, f, sk)) in per {
        let mut c = Check::new(
            format!("aegisq.bench.kat.{}", slug(&prov.replace(':', "-"))),
            format!("Known-answer tests: {prov}"),
            EvidenceKind::Observed,
        )
        .measure("pass", p)
        .measure("fail", f)
        .measure("skip", sk);
        let vd = bench_verdict(p, f);
        if vd == CheckVerdict::Inconclusive {
            c = c.reason("every case was skipped (unsupported)");
        }
        checks.push(c.verdict(vd));
    }
    let mut r = AcceptanceReport::new(subject("aegisq-bench", false), checks);
    r.limitations
        .push("a known-answer-test pass is not FIPS 140-3 or CAVP validation".into());
    r
}

fn bench_sizes(v: &Value) -> AcceptanceReport {
    let (p, f, sk) = (
        n(v, "/totals/pass"),
        n(v, "/totals/fail"),
        n(v, "/totals/skip"),
    );
    let mut c = Check::new(
        "aegisq.bench.sizes",
        "Published key, ciphertext and signature sizes match",
        EvidenceKind::Observed,
    )
    .measure("pass", p)
    .measure("fail", f)
    .measure("skip", sk);
    let vd = bench_verdict(p, f);
    if vd == CheckVerdict::Inconclusive {
        c = c.reason("every size check was skipped");
    }
    let mut checks = vec![c.verdict(vd)];
    for h in v
        .pointer("/handshake/results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(g) = s(h, "/group") else { continue };
        checks.push(
            Check::new(
                format!("aegisq.bench.handshake.{}", slug(g)),
                format!("Handshake bytes with {g} (capacity data)"),
                EvidenceKind::Observed,
            )
            .verdict(CheckVerdict::Info)
            .measure("total", n(h, "/total"))
            .measure("client_to_server", n(h, "/client_to_server"))
            .measure("server_to_client", n(h, "/server_to_client")),
        );
    }
    AcceptanceReport::new(subject("aegisq-bench", false), checks)
}

fn diff(v: &Value) -> AcceptanceReport {
    let best_effort = v.get("best_effort").and_then(Value::as_bool) == Some(true);
    let mut c = Check::new(
        "aegisq.diff",
        "Change in the cryptographic inventory",
        EvidenceKind::Static,
    )
    .attr("best_effort", best_effort.to_string());
    if best_effort {
        c = c
            .reason("matching was fuzzy (a CBOM without per-occurrence identity); counts withheld")
            .verdict(CheckVerdict::Inconclusive);
    } else {
        for ch in CHANGES {
            c = c.measure(format!("counts.{ch}"), n(v, &format!("/counts/{ch}")));
        }
        for field in ["total", "action_required", "pq_safe", "suppressed"] {
            let b = n(v, &format!("/before/summary/{field}"));
            let a = n(v, &format!("/after/summary/{field}"));
            c = c
                .measure(format!("before.{field}"), b)
                .measure(format!("after.{field}"), a)
                .measure(format!("delta.{field}"), a - b);
        }
        for p in PRIORITIES {
            let b = n(v, &format!("/before/summary/by_priority/{p}"));
            let a = n(v, &format!("/after/summary/by_priority/{p}"));
            c = c.measure(format!("delta.priority.{p}"), a - b);
        }
        c = c.verdict(CheckVerdict::Info);
    }
    AcceptanceReport::new(
        subject(s(v, "/after/subject").unwrap_or(""), false),
        vec![c],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detection_and_version() {
        assert_eq!(
            detect(&json!({"tool": "aegisq", "findings": []})).unwrap(),
            DocKind::Scan
        );
        assert_eq!(
            detect(&json!({"tool": "aegisq", "findings": [], "live_probe": true})).unwrap(),
            DocKind::Probe
        );
        assert_eq!(
            detect(&json!({"tool": "aegisq", "format": "aegisq-policy-check"})).unwrap(),
            DocKind::PolicyCheck
        );
        assert!(detect(&json!({"bomFormat": "CycloneDX"})).is_err());
        assert!(detect(&json!({"tool": "other"})).is_err());
        assert!(check_schema_version(&json!({"schema_version": "2"})).is_err());
        assert!(check_schema_version(&json!({})).is_ok());
    }
}
