//! Policy-engine results as acceptance evidence: OPA/Rego (through
//! `conftest test -o json` or `opa eval --format json`) and Kyverno
//! (`PolicyReport` / `ClusterPolicyReport`, from the cluster or from
//! `kyverno apply --policy-report -o json`).
//!
//! The evidence kind follows where the result came from. A policy run over
//! files (conftest, `opa eval`, `kyverno apply`) describes what the
//! manifests ask for: `static`. A PolicyReport read back from a cluster
//! (it has `metadata.uid`) describes admitted resources: `observed`.
//! `--evidence` overrides either.
//!
//! - conftest: one check per file, `policy.conftest.<file>`; any failure
//!   fails it, warnings are reasons. A file no policy evaluated (no
//!   successes and no failures) is inconclusive.
//! - `opa eval`: one check per query expression, `policy.opa.<query>`. A
//!   set or array of deny messages passes when empty; a boolean passes when
//!   true, but a rule named after what is wrong (`deny`, `violation`,
//!   `not_allowed`, …) when false. A list under a name for what is right
//!   (`allow`, `passed`), and any other value, is inconclusive.
//! - Kyverno: one check per policy rule, `policy.kyverno.<policy>.<rule>`,
//!   over every resource it reported on: any `fail` fails it, any `error`
//!   makes it inconclusive, `skip` alone is informational.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Engine {
    /// `conftest test -o json` or `opa eval --format json`
    Opa,
    /// Kyverno PolicyReport / ClusterPolicyReport JSON
    Kyverno,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum EvidenceOverride {
    Static,
    Observed,
}

#[derive(Debug, Clone)]
pub struct PolicyImportOptions {
    pub engine: Engine,
    pub subject: Option<String>,
    pub evidence: Option<EvidenceOverride>,
}

fn id_part(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if t.is_empty() { "_".into() } else { t }
}

fn msgs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|m| match m.get("msg") {
                    Some(Value::String(s)) => s.clone(),
                    _ => match m {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    },
                })
                .collect()
        })
        .unwrap_or_default()
}

fn conftest(v: &[Value], kind: EvidenceKind) -> Vec<Check> {
    let mut checks = Vec::new();
    for file in v {
        let name = file
            .get("filename")
            .and_then(Value::as_str)
            .unwrap_or("input");
        let ns = file
            .get("namespace")
            .and_then(Value::as_str)
            .unwrap_or("main");
        let successes = file.get("successes").and_then(Value::as_u64).unwrap_or(0);
        let failures = msgs(file.get("failures"));
        let warnings = msgs(file.get("warnings"));
        let exceptions = msgs(file.get("exceptions"));
        let mut c = Check::new(
            format!("policy.conftest.{}.{}", id_part(name), id_part(ns)),
            format!("Rego policies in `{ns}` over {name}"),
            kind,
        )
        .measure("successes", successes as f64)
        .measure("failures", failures.len() as f64)
        .measure("warnings", warnings.len() as f64)
        .measure("exceptions", exceptions.len() as f64)
        .attr("engine", "conftest")
        .attr("file", name.to_string());
        for f in &failures {
            c = c.reason(format!("deny: {f}"));
        }
        for w in &warnings {
            c = c.reason(format!("warn: {w}"));
        }
        for e in &exceptions {
            c = c.reason(format!("exception: {e}"));
        }
        let verdict = if !failures.is_empty() {
            CheckVerdict::Fail
        } else if !warnings.is_empty() {
            // A `warn` rule matched: a soft failure for a person to judge.
            CheckVerdict::Inconclusive
        } else if successes == 0 {
            c = c.reason("no policy passed on this file");
            CheckVerdict::Inconclusive
        } else {
            CheckVerdict::Pass
        };
        checks.push(c.verdict(verdict));
    }
    checks
}

/// What the name of the rule a query asks for says about its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sense {
    /// True, or an entry, is bad news: `data.main.deny`.
    Wrong,
    /// True, or an entry, is good news: `data.authz.allow`.
    Right,
    /// The name does not say, or the query is an expression of its own.
    Unnamed,
}

fn sense(query: &str) -> Sense {
    const WRONG: &[&str] = &[
        "deny",
        "denied",
        "denies",
        "violation",
        "violations",
        "violated",
        "violates",
        "error",
        "errors",
        "fail",
        "fails",
        "failed",
        "failure",
        "failures",
        "block",
        "blocked",
        "forbid",
        "forbidden",
        "reject",
        "rejected",
        "refuse",
        "refused",
        "insecure",
        "unsafe",
        "invalid",
        "unauthorized",
        "unauthorised",
        "noncompliant",
        "vulnerable",
        "disallow",
        "disallowed",
        "issue",
        "issues",
        "finding",
        "findings",
        "warn",
        "warning",
        "warnings",
        "bad",
    ];
    const RIGHT: &[&str] = &[
        "allow",
        "allowed",
        "allows",
        "pass",
        "passed",
        "passes",
        "compliant",
        "ok",
        "valid",
        "authorized",
        "authorised",
        "permit",
        "permitted",
        "secure",
        "safe",
        "approved",
        "accept",
        "accepted",
        "success",
        "successes",
    ];
    // A reference: `data.main.deny`, `data.main["deny"]`, `data.main.deny[x]`.
    let query = query.trim();
    let reference = !query.is_empty()
        && query
            .chars()
            .all(|c| c.is_alphanumeric() || "._-[]\"'$/".contains(c));
    let negated = query.strip_prefix("not ").map(str::trim);
    if let Some(q) = negated {
        return match sense(q) {
            Sense::Wrong => Sense::Right,
            Sense::Right => Sense::Wrong,
            Sense::Unnamed => Sense::Unnamed,
        };
    }
    if !reference {
        return Sense::Unnamed;
    }
    // The last segment whose name says anything: what follows it is an index.
    let segments: Vec<&str> = query
        .split(['.', '[', ']', '"', '\''])
        .filter(|s| !s.is_empty())
        .collect();
    for seg in segments.iter().rev().take(2) {
        let mut words = Vec::new();
        for part in seg.split(['_', '-', '/']) {
            // camelCase too.
            let mut word = String::new();
            for c in part.chars() {
                if c.is_uppercase() && word.chars().last().is_some_and(char::is_lowercase) {
                    words.push(std::mem::take(&mut word));
                }
                word.push(c.to_ascii_lowercase());
            }
            words.push(word.to_ascii_lowercase());
        }
        let has = |of: &[&str]| words.iter().any(|w| of.contains(&w.as_str()));
        let inverted = words
            .iter()
            .any(|w| ["no", "not", "non", "is_not", "without", "un"].contains(&w.as_str()));
        match (has(WRONG), has(RIGHT)) {
            (true, false) | (true, true) => {
                return if inverted { Sense::Right } else { Sense::Wrong };
            }
            (false, true) => return if inverted { Sense::Wrong } else { Sense::Right },
            (false, false) => {}
        }
    }
    Sense::Unnamed
}

fn opa_eval(v: &Value, kind: EvidenceKind) -> Result<Vec<Check>> {
    let results = v
        .get("result")
        .and_then(Value::as_array)
        .context("`opa eval` output has no `result` array (an undefined query has none)")?;
    let mut checks = Vec::new();
    let mut n = 0usize;
    for r in results {
        for e in r
            .get("expressions")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            n += 1;
            let text = e
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("expression{n}"));
            let mut c = Check::new(
                format!("policy.opa.{}", id_part(&text)),
                format!("Rego query `{text}`"),
                kind,
            )
            .attr("engine", "opa")
            .attr("query", text.clone());
            let sense = sense(&text);
            let verdict = match e.get("value") {
                Some(Value::Array(a)) if sense == Sense::Right => {
                    c = c.reason(format!(
                        "`{text}` is a list of {} under a name for what is right: that does not say what is wrong; query the rule that denies",
                        a.len()
                    ));
                    CheckVerdict::Inconclusive
                }
                Some(Value::Array(a)) => {
                    c = c.measure("violations", a.len() as f64);
                    for m in msgs(Some(&Value::Array(a.clone()))).iter().take(10) {
                        c = c.reason(format!("deny: {m}"));
                    }
                    if a.is_empty() {
                        CheckVerdict::Pass
                    } else {
                        CheckVerdict::Fail
                    }
                }
                Some(Value::Bool(true)) if sense == Sense::Wrong => {
                    c = c.reason(format!("`{text}` is true"));
                    CheckVerdict::Fail
                }
                Some(Value::Bool(false)) if sense == Sense::Wrong => CheckVerdict::Pass,
                Some(Value::Bool(true)) => CheckVerdict::Pass,
                Some(Value::Bool(false)) => {
                    c = c.reason("the query evaluated to false");
                    CheckVerdict::Fail
                }
                other => {
                    c = c.reason(format!(
                        "the query's value {} is neither a deny set nor a boolean",
                        other
                            .map(Value::to_string)
                            .unwrap_or_else(|| "(none)".into())
                    ));
                    CheckVerdict::Inconclusive
                }
            };
            checks.push(c.verdict(verdict));
        }
    }
    if checks.is_empty() {
        bail!("`opa eval` output has no expressions: the query was undefined");
    }
    Ok(checks)
}

fn kyverno(reports: &[&Value], kind: EvidenceKind) -> Vec<Check> {
    // (policy, rule) -> (pass, fail, warn, error, skip, messages)
    let mut rules: BTreeMap<(String, String), [usize; 5]> = BTreeMap::new();
    let mut why: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for rep in reports {
        for r in rep
            .get("results")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let policy = r.get("policy").and_then(Value::as_str).unwrap_or("?");
            let rule = r.get("rule").and_then(Value::as_str).unwrap_or("?");
            let key = (policy.to_string(), rule.to_string());
            let slot = match r.get("result").and_then(Value::as_str) {
                Some("pass") => 0,
                Some("fail") => 1,
                Some("warn") => 2,
                Some("error") => 3,
                Some("skip") => 4,
                _ => 3,
            };
            rules.entry(key.clone()).or_default()[slot] += 1;
            if slot != 0 && slot != 4 {
                let res = r
                    .get("resources")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .map(|o| {
                        format!(
                            "{} {}/{}",
                            o.get("kind").and_then(Value::as_str).unwrap_or("?"),
                            o.get("namespace").and_then(Value::as_str).unwrap_or("-"),
                            o.get("name").and_then(Value::as_str).unwrap_or("?")
                        )
                    })
                    .unwrap_or_default();
                let msg = r.get("message").and_then(Value::as_str).unwrap_or("");
                let label = ["pass", "fail", "warn", "error", "skip"][slot];
                let list = why.entry(key).or_default();
                if list.len() < 5 {
                    list.push(format!("{label}: {res}: {msg}"));
                }
            }
        }
    }
    let mut checks = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for ((policy, rule), [pass, fail, warn, error, skip]) in rules {
        // `a.b`/`c` and `a`/`b.c` read the same once joined: a second
        // owner of an id gets a digest of the pair appended.
        let mut id = format!("policy.kyverno.{}.{}", id_part(&policy), id_part(&rule));
        if !ids.insert(id.clone()) {
            let d = crate::accept::evidence::sha256_hex(format!("{policy}\0{rule}").as_bytes());
            id = format!("{id}~{}", &d[..12]);
            ids.insert(id.clone());
        }
        let mut c = Check::new(id, format!("Kyverno {policy}/{rule}"), kind)
            .measure("pass", pass as f64)
            .measure("fail", fail as f64)
            .measure("warn", warn as f64)
            .measure("error", error as f64)
            .measure("skip", skip as f64)
            .attr("engine", "kyverno");
        for w in why
            .get(&(policy.clone(), rule.clone()))
            .cloned()
            .unwrap_or_default()
        {
            c = c.reason(w);
        }
        // `warn` is a failed rule whose policy is not enforced: a person
        // decides, it is not a pass.
        let verdict = if fail > 0 {
            CheckVerdict::Fail
        } else if error > 0 || warn > 0 {
            if warn > 0 {
                c = c.reason(format!(
                    "{warn} result(s) failed as warnings (policy not enforced)"
                ));
            }
            CheckVerdict::Inconclusive
        } else if pass > 0 {
            CheckVerdict::Pass
        } else {
            c = c.reason("the rule matched no resource (skipped everywhere)");
            CheckVerdict::Info
        };
        checks.push(c.verdict(verdict));
    }
    checks
}

/// Imports one policy-engine result file.
pub fn import(path: &Path, opts: &PolicyImportOptions) -> Result<AcceptanceReport> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let v: Value =
        serde_json::from_slice(&raw).with_context(|| format!("{} is not JSON", path.display()))?;
    let forced = opts.evidence.map(|e| match e {
        EvidenceOverride::Static => EvidenceKind::Static,
        EvidenceOverride::Observed => EvidenceKind::Observed,
    });
    let (checks, source_kind, limitation) = match opts.engine {
        Engine::Opa => {
            let kind = forced.unwrap_or(EvidenceKind::Static);
            if let Some(arr) = v.as_array() {
                (
                    conftest(arr, kind),
                    "conftest",
                    "Covers the Rego policies conftest loaded, over the files it was given",
                )
            } else {
                (
                    opa_eval(&v, kind)?,
                    "opa-eval",
                    "Covers the evaluated query only, over the input it was given",
                )
            }
        }
        Engine::Kyverno => {
            let reports: Vec<&Value> = match v.get("kind").and_then(Value::as_str) {
                Some("PolicyReport" | "ClusterPolicyReport") => vec![&v],
                Some(k) if k.ends_with("List") => v
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().collect())
                    .unwrap_or_default(),
                _ => bail!(
                    "{} is not a Kyverno PolicyReport, ClusterPolicyReport or a list of them",
                    path.display()
                ),
            };
            let from_cluster = reports.iter().any(|r| r.pointer("/metadata/uid").is_some());
            let kind = forced.unwrap_or(if from_cluster {
                EvidenceKind::Observed
            } else {
                EvidenceKind::Static
            });
            (
                kyverno(&reports, kind),
                "kyverno",
                "Covers the Kyverno policies that ran and the resources they reported on; a resource no policy matched is not in the report",
            )
        }
    };
    if checks.is_empty() {
        bail!("{} holds no policy results", path.display());
    }
    let digest = sha256_hex(&raw);
    let default_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "policy".into());
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Infrastructure,
            name: opts.subject.clone().unwrap_or(default_name),
            version: None,
            digest: None,
        },
        checks,
    );
    report.sources.push(SourceRef {
        kind: source_kind.into(),
        path: path.to_string_lossy().into_owned(),
        digest: format!("sha256:{digest}"),
    });
    report.limitations.push(limitation.into());
    report.refresh_verdict();
    Ok(report)
}
