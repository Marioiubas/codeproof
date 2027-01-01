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
//!   `not_allowed`, …) when false, and one whose name only touches on it
//!   (`block_public_access`, `missing_labels`, `deny == true or …`) is
//!   inconclusive. A list under a name for what is right (`allow`,
//!   `passed_checks`) is inconclusive, but not one of what is missing or
//!   outside of that (`missing_approved_labels`); so is any other value.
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

/// The [`SourceRef::kind`]s of results over files or a cluster.
pub(crate) const SOURCES: &[&str] = &["conftest", "opa-eval", "kyverno"];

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

/// The list `of` holds under `field`; none where there is no such field, or
/// `null`, as Go writes an empty one. Anything else was read as an empty list,
/// and `"failures": 2` passed (1.0.0-rc.12).
fn list<'a>(of: &'a Value, field: &str) -> Result<&'a [Value]> {
    match of.get(field) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => bail!("`{field}` is not a list, so what it says is not known"),
    }
}

fn conftest(v: &[Value], kind: EvidenceKind) -> Result<Vec<Check>> {
    let mut checks = Vec::new();
    for file in v {
        for field in ["failures", "warnings", "exceptions"] {
            list(file, field)?;
        }
        let named = |field: &str, or: &'static str| {
            let given = file.get(field).and_then(Value::as_str);
            given.unwrap_or(or).to_string()
        };
        let (name, ns) = (named("filename", "input"), named("namespace", "main"));
        // Two files can read the same as an id (`a/b.yaml`, `a_b.yaml`). They
        // share it, so that a rule which names one judges both: with ids of
        // their own, a file that passes could take the place of one that
        // fails. The title tells them apart.
        let id = format!("policy.conftest.{}.{}", id_part(&name), id_part(&ns));
        let successes = file.get("successes").and_then(Value::as_u64).unwrap_or(0);
        let failures = msgs(file.get("failures"));
        let warnings = msgs(file.get("warnings"));
        let exceptions = msgs(file.get("exceptions"));
        let mut c = Check::new(id, format!("Rego policies in `{ns}` over {name}"), kind)
            .measure("successes", successes as f64)
            .measure("failures", failures.len() as f64)
            .measure("warnings", warnings.len() as f64)
            .measure("exceptions", exceptions.len() as f64)
            .attr("engine", "conftest")
            .attr("file", name.clone());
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
    Ok(checks)
}

/// What the name of the rule a query asks for says about its value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sense {
    /// True, or an entry, is bad news: `data.main.deny`.
    Wrong,
    /// True, or an entry, is good news: `data.authz.allow`.
    Right,
    /// The name does not say: `data.main.encrypted`.
    Unnamed,
    /// It names something wrong or right together with something else
    /// (`block_public_access`, `count(data.main.deny) > 0`), so whether true
    /// is good news cannot be told.
    Unclear,
}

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
    "prohibit",
    "prohibited",
    "breach",
    "breaches",
    "breached",
    "illegal",
    "infraction",
    "infractions",
    "problem",
    "problems",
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
/// What is right after one of these is what is not there, or not kept to
/// (`missing_approved_labels`, `ports_outside_allowed_range`), and so is
/// what stands before one that ends the name (`approved_labels_missing`).
const LACKING: &[&str] = &[
    "missing",
    "absent",
    "lack",
    "lacks",
    "lacking",
    "outside",
    "beyond",
    "exceed",
    "exceeds",
    "exceeding",
    "exceeded",
    "unsafe",
];
const NOT: &[&str] = &["no", "not", "non", "without", "un", "never"];
// Words that change nothing about the ones beside them.
const FILLER: &[&str] = &[
    "is", "has", "have", "any", "all", "the", "are", "list", "set",
];

fn words_of(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut before = ' ';
    for c in name.chars() {
        // camelCase too, but not each letter of `DENY`.
        if !c.is_alphanumeric() || (c.is_uppercase() && before.is_lowercase()) {
            words.push(String::new());
        }
        if c.is_alphanumeric() {
            words
                .last_mut()
                .expect("one is always there")
                .extend(c.to_lowercase());
        }
        before = c;
    }
    words.retain(|w| !w.is_empty() && !FILLER.contains(&w.as_str()));
    words
}

/// How many of `words` say wrong, right and not.
fn says(words: &[String]) -> (usize, usize, usize) {
    let count = |of: &[&str]| words.iter().filter(|w| of.contains(&w.as_str())).count();
    (count(WRONG), count(RIGHT), count(NOT))
}

/// A plain reference: `data.main.deny`, `data.main["deny"]`,
/// `data.main.deny[x]`.
fn is_reference(q: &str) -> bool {
    !q.is_empty()
        && q.chars()
            .all(|c| c.is_alphanumeric() || "._-[]\"'$/".contains(c))
}

/// Whether what a query lists is good news, by the names in it:
/// `compliant_buckets`, `passed_checks`. Then an empty list is no proof that
/// nothing is wrong, nor an entry a violation (1.0.0-rc.5 audit).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listed {
    Right,
    /// Something wrong and something right: `failed_allow_rules`.
    Both,
    /// Something wrong (`deny_messages`), or nothing that says
    /// (`public_buckets`).
    Other,
}

fn listed(query: &str) -> Listed {
    let of = |name: &str| {
        let mut words = words_of(name);
        // `deny_if_not_allowed` names its condition, too.
        let condition = |w: &String| ["if", "when", "unless"].contains(&w.as_str());
        words.truncate(words.iter().position(condition).unwrap_or(words.len()));
        let lacking = words.iter().position(|w| LACKING.contains(&w.as_str()));
        let (wrong, mut right, not) = says(&words[..lacking.unwrap_or(words.len())]);
        if lacking.is_some_and(|at| at + 1 == words.len()) {
            right = 0;
        }
        match (wrong > 0 || lacking.is_some(), right > 0) {
            (false, false) => None,
            (true, true) => Some(Listed::Both),
            // `not_allowed` is wrong, and `not_denied` right.
            (wrong, _) if wrong == (not % 2 == 1) => Some(Listed::Right),
            _ => Some(Listed::Other),
        }
    };
    let query = query.trim();
    if is_reference(query) {
        let segments = query.split(['.', '[', ']', '"', '\'']);
        let mut named = segments.filter(|s| !s.is_empty()).rev();
        // `allowed.users` are allowed, too.
        return named.by_ref().take(2).find_map(of).unwrap_or(Listed::Other);
    }
    let names = query.split(|c: char| !(c.is_alphanumeric() || "_-".contains(c)));
    let named: Vec<Listed> = names.filter_map(of).collect();
    if named.iter().all(|l| *l == Listed::Other) {
        Listed::Other
    } else if named.iter().all(|l| *l == Listed::Right) {
        Listed::Right
    } else {
        Listed::Both
    }
}

fn sense(query: &str) -> Sense {
    let of_name = |name: &str| {
        let words = words_of(name);
        let (wrong, right, not) = says(&words);
        match (wrong, right) {
            (0, 0) if words.iter().any(|w| LACKING.contains(&w.as_str())) => Sense::Unclear,
            (0, 0) => Sense::Unnamed,
            _ if wrong + right + not < words.len() || (wrong > 0 && right > 0) || not > 1 => {
                Sense::Unclear
            }
            (0, _) if not == 0 => Sense::Right,
            (_, 0) if not == 0 => Sense::Wrong,
            (0, _) => Sense::Wrong,
            _ => Sense::Right,
        }
    };
    let opposite = |s: Sense| match s {
        Sense::Wrong => Sense::Right,
        Sense::Right => Sense::Wrong,
        other => other,
    };
    let query = query.trim();
    if let Some(q) = query.strip_prefix("not ") {
        return opposite(sense(q));
    }
    if !is_reference(query) {
        // The two comparisons that say what a reference would.
        if let Some(q) = query.strip_suffix("== true").map(str::trim)
            && is_reference(q)
        {
            return sense(q);
        }
        if let Some(q) = query
            .strip_prefix("count(")
            .and_then(|q| q.strip_suffix("== 0"))
            .and_then(|q| q.trim().strip_suffix(')'))
            && sense(q) == Sense::Wrong
        {
            return Sense::Right;
        }
        let says = query
            .split(|c: char| !(c.is_alphanumeric() || "_-".contains(c)))
            .any(|name| of_name(name) != Sense::Unnamed);
        return if says { Sense::Unclear } else { Sense::Unnamed };
    }
    let quoted = query.ends_with("\"]") || query.ends_with("']");
    let indexed = query.ends_with(']') && !quoted;
    let mut segments = query
        .split(['.', '[', ']', '"', '\''])
        .filter(|s| !s.is_empty())
        .rev();
    let last = of_name(segments.next().unwrap_or_default());
    if last != Sense::Unnamed {
        return last;
    }
    // `deny[x]` is an entry of `deny`; `deny.enabled` is something else.
    match of_name(segments.next().unwrap_or_default()) {
        above if indexed => above,
        Sense::Wrong => Sense::Unclear,
        _ => Sense::Unnamed,
    }
}

fn opa_eval(v: &Value, kind: EvidenceKind) -> Result<Vec<Check>> {
    let results = v
        .get("result")
        .and_then(Value::as_array)
        .context("`opa eval` output has no `result` array (an undefined query has none)")?;
    // `--show-builtin-errors`: a call that failed left its rule undefined, so
    // what a query did not find may be there.
    let errors = match v.get("errors") {
        None | Some(Value::Null) => 0,
        Some(Value::Array(a)) => a.len(),
        Some(_) => 1,
    };
    let mut checks = Vec::new();
    let expressions: Vec<&Value> = results
        .iter()
        .filter_map(|r| r.get("expressions")?.as_array())
        .flatten()
        .collect();
    for (n, e) in expressions.into_iter().enumerate() {
        let text = match e.get("text").and_then(Value::as_str) {
            Some(text) => text.to_string(),
            None => format!("expression{}", n + 1),
        };
        let id = format!("policy.opa.{}", id_part(&text));
        let mut c = Check::new(id, format!("Rego query `{text}`"), kind)
            .attr("engine", "opa")
            .attr("query", text.clone());
        let (sense, listed) = (sense(&text), listed(&text));
        let verdict = match e.get("value") {
            Some(Value::Array(a)) if listed == Listed::Right => {
                c = c.reason(format!(
                    "`{text}` is a list of {} under a name for what is right: that does not say what is wrong; query the rule that denies",
                    a.len()
                ));
                CheckVerdict::Inconclusive
            }
            Some(Value::Array(a)) if listed == Listed::Both && a.is_empty() => {
                c = c.reason(format!(
                    "`{text}` is an empty list, and its name does not say whether that is good; query a rule named `deny`"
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
            Some(Value::Bool(b)) if sense == Sense::Unclear => {
                c = c.reason(format!(
                    "`{text}` is {b}, and its name does not say whether that is good; query a rule named `deny` or `allow`"
                ));
                CheckVerdict::Inconclusive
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
        let verdict = if errors > 0 && verdict == CheckVerdict::Pass {
            c = c.reason(format!(
                "the output lists {errors} error(s) of the evaluation under `errors`, and a rule in which a call fails is undefined, not met: correct them and evaluate again"
            ));
            CheckVerdict::Inconclusive
        } else {
            verdict
        };
        checks.push(c.verdict(verdict));
    }
    if checks.is_empty() {
        bail!("`opa eval` output has no expressions: the query was undefined");
    }
    Ok(checks)
}

fn kyverno(reports: &[&Value], kind: EvidenceKind) -> Result<Vec<Check>> {
    // (policy, rule) -> (pass, fail, warn, error, skip, messages)
    let mut rules: BTreeMap<(String, String), [usize; 5]> = BTreeMap::new();
    let mut why: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for rep in reports {
        for r in list(rep, "results")? {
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
    for ((policy, rule), [pass, fail, warn, error, skip]) in &rules {
        let id = format!("policy.kyverno.{}.{}", id_part(policy), id_part(rule));
        let (pass, fail, warn, error, skip) = (*pass, *fail, *warn, *error, *skip);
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
    part_namesakes(&mut checks, rules.keys());
    withhold_for_summary(reports, kind, &mut checks);
    Ok(checks)
}

/// Policy `a.b` with rule `c` and policy `a` with rule `b.c` read the same as
/// an id. The one with the worst verdict keeps it, so that a rule which names
/// the id never judges a pass in place of a failure; the others get a digest
/// of their names appended.
fn part_namesakes<'a>(checks: &mut [Check], names: impl Iterator<Item = &'a (String, String)>) {
    let rank = |v: CheckVerdict| match v {
        CheckVerdict::Fail => 0,
        CheckVerdict::Inconclusive => 1,
        CheckVerdict::Info => 2,
        CheckVerdict::Pass => 3,
    };
    let mut worst: BTreeMap<String, (u8, usize)> = BTreeMap::new();
    for (i, c) in checks.iter().enumerate() {
        let at = (rank(c.verdict), i);
        let first = worst.entry(c.id.clone()).or_insert(at);
        *first = at.min(*first);
    }
    for ((i, c), (policy, rule)) in checks.iter_mut().enumerate().zip(names) {
        if worst.get(&c.id).is_some_and(|(_, owner)| *owner != i) {
            let digest = sha256_hex(format!("{policy}\0{rule}").as_bytes());
            c.id = format!("{}~{}", c.id, &digest[..12]);
        }
    }
}

/// A PolicyReport also counts its results. When it counts more that went
/// wrong than it lists, the rest is missing from the file: nothing in it
/// shows that a rule holds (1.0.0-rc.5 audit).
fn withhold_for_summary(reports: &[&Value], kind: EvidenceKind, checks: &mut Vec<Check>) {
    let mut missing = Vec::new();
    let mut failed = false;
    for rep in reports {
        let results = rep.get("results").and_then(Value::as_array);
        let summary = rep.get("summary").filter(|s| !s.is_null());
        if summary.is_some_and(|s| !s.is_object()) {
            missing.push(
                "`summary` of the report has no counts, so it is not known whether results are missing"
                    .into(),
            );
        }
        for what in ["fail", "warn", "error"] {
            let listed = results.into_iter().flatten();
            let listed = listed.filter(|r| r.get("result").and_then(Value::as_str) == Some(what));
            let listed = listed.count() as u64;
            let counted = rep.pointer(&format!("/summary/{what}"));
            let counted = counted.filter(|c| !c.is_null());
            if counted.is_some_and(|c| !c.is_u64()) {
                missing.push(format!(
                    "`summary.{what}` of the report is not a count, so it is not known whether results are missing"
                ));
            }
            let counted = counted.and_then(Value::as_u64).unwrap_or(0);
            if counted > listed {
                failed |= what == "fail";
                missing.push(format!(
                    "the summary of the report counts {counted} result(s) with `{what}`, and it lists {listed}: results are missing from the file"
                ));
            }
        }
    }
    if missing.is_empty() {
        return;
    }
    for c in checks.iter_mut() {
        if matches!(c.verdict, CheckVerdict::Pass | CheckVerdict::Info) {
            c.verdict = CheckVerdict::Inconclusive;
            c.reasons.extend(missing.iter().take(5).cloned());
        }
    }
    let mut c = Check::new(
        "policy.kyverno.summary",
        "Every result that the Kyverno report counts is listed",
        kind,
    )
    .attr("engine", "kyverno")
    .verdict(if failed {
        CheckVerdict::Fail
    } else {
        CheckVerdict::Inconclusive
    });
    c.reasons = missing;
    checks.push(c);
}

/// Imports one policy-engine result file.
pub fn import(path: &Path, opts: &PolicyImportOptions) -> Result<AcceptanceReport> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let v = crate::schemas::foreign_json(&raw)
        .with_context(|| format!("{} is not JSON that can be read", path.display()))?;
    let forced = opts.evidence.map(|e| match e {
        EvidenceOverride::Static => EvidenceKind::Static,
        EvidenceOverride::Observed => EvidenceKind::Observed,
    });
    let (checks, source_kind, limitation) = match opts.engine {
        Engine::Opa => {
            let kind = forced.unwrap_or(EvidenceKind::Static);
            if let Some(arr) = v.as_array() {
                (
                    conftest(arr, kind)?,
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
                // The same in the group to which Kyverno has moved.
                Some("Report" | "ClusterReport")
                    if (v.get("apiVersion").and_then(Value::as_str))
                        .is_some_and(|g| g.starts_with("openreports.io/")) =>
                {
                    vec![&v]
                }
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
            // One of a cluster says nothing of those beside it.
            let has_uid = |r: &&Value| {
                let uid = r.pointer("/metadata/uid").and_then(Value::as_str);
                uid.is_some_and(|uid| !uid.trim().is_empty())
            };
            let from_cluster = reports.iter().all(has_uid);
            let kind = forced.unwrap_or(if from_cluster {
                EvidenceKind::Observed
            } else {
                EvidenceKind::Static
            });
            (
                kyverno(&reports, kind)?,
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
