//! Model evaluation: score predictions against a dataset, and compare a
//! candidate with a baseline on the same items.
//!
//! The result is `statistical` evidence. It says how often the model was
//! right on *this* dataset, with a Wilson interval; it is not a statement
//! about inputs outside the dataset.
//!
//! Dataset lines: `{"id": …, "input": …, "expected": …}`.
//! Prediction lines: `{"id": …, "output": …, "error"?: "…",
//! "latency_ms"?: n, "cost_usd"?: n, "finish_reason"?: "…"}`. A missing or errored prediction
//! counts as a failure and is also reported separately as an error.
//! Latency and cost of a run in which only some items have one are
//! inconclusive: the slow ones may be those that have none. An answer whose
//! `finish_reason` says that it was cut off is scored as it is, and named.

use super::numbers;
use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use crate::accept::policy::percent;
use crate::accept::stats::{
    bootstrap_mean_interval, bootstrap_resolves, clopper_pearson_interval, mcnemar_exact_p,
    paired_difference_exact_interval, paired_difference_interval, quantile, whole_items,
    wilson_interval, wilson_interval_of,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// How a prediction is compared with the expected value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Scorer {
    /// JSON values equal (strings compared exactly)
    Exact,
    /// Strings equal after trimming, lowercasing and collapsing whitespace
    Normalized,
    /// The output string contains the expected string (normalized)
    Contains,
    /// Both parse as JSON (a string holding JSON is parsed) and are equal
    Json,
    /// Both are numbers within `tolerance`
    Numeric,
}

impl Scorer {
    pub fn metric_name(&self) -> &'static str {
        match self {
            Self::Exact => "exact_match",
            Self::Normalized => "normalized_match",
            Self::Contains => "contains",
            Self::Json => "json_match",
            Self::Numeric => "numeric_match",
        }
    }

    pub fn score(&self, expected: &Value, output: &Value, tolerance: f64) -> bool {
        match self {
            Self::Exact => expected == output,
            Self::Normalized => normalize(expected) == normalize(output),
            Self::Contains => {
                let wanted = normalize(expected);
                !wanted.is_empty() && normalize(output).contains(&wanted)
            }
            // Text that is not JSON on both sides is not a match.
            Self::Json => as_json(expected).is_some_and(|e| as_json(output) == Some(e)),
            Self::Numeric => match (as_number(expected), as_number(output)) {
                (Some(e), Some(o)) => numbers::within(&e, &o, tolerance),
                _ => false,
            },
        }
    }
}

impl Scorer {
    /// Why this scorer cannot judge an item with this expected value: every
    /// answer, or none, would match it (1.0.0-rc.3 audit).
    pub fn unusable(&self, expected: &Value) -> Option<&'static str> {
        match self {
            Self::Json if as_json(expected).is_none() => {
                Some("is not JSON, so no answer can match it; use the exact or normalized scorer")
            }
            Self::Contains if normalize(expected).is_empty() => {
                Some("is empty, so every answer contains it")
            }
            Self::Numeric if as_number(expected).is_none() => {
                Some("is not a number, so no answer can match it")
            }
            _ => None,
        }
    }

    /// Refuses a dataset with an item this scorer cannot judge.
    pub fn check(&self, ds: &Dataset) -> Result<()> {
        for it in &ds.items {
            if let Some(why) = self.unusable(&it.expected) {
                bail!(
                    "{}: the expected value of item {:?} {why}",
                    ds.path.display(),
                    it.id
                );
            }
        }
        Ok(())
    }
}

fn text(v: &Value) -> String {
    match (v, numbers::digits(v)) {
        (Value::String(s), _) => s.clone(),
        (_, Some(digits)) => digits.to_string(),
        (other, None) => other.to_string(),
    }
}

fn normalize(v: &Value) -> String {
    text(v)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn as_json(v: &Value) -> Option<Value> {
    match v {
        Value::String(s) => numbers::parse(s.trim()).ok(),
        other => Some(other.clone()),
    }
}

/// The number in `v` as it is written.
fn as_number(v: &Value) -> Option<String> {
    let written = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        other => numbers::digits(other)?.to_string(),
    };
    written.parse::<f64>().is_ok().then_some(written)
}

fn id_key(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        other => numbers::digits(other).map(str::to_string),
    }
}

/// One dataset item.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    /// What the model is given (`input`, else `prompt`, else `question`).
    pub input: Value,
    pub expected: Value,
    /// Scalar attributes that `--slice-by` can group on: every top-level
    /// string, number or boolean other than the id, input and expected
    /// value, and the same inside a `metadata` object.
    pub attributes: BTreeMap<String, String>,
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        other => numbers::digits(other).map(str::to_string),
    }
}

/// A loaded dataset with its digest.
#[derive(Debug, Clone)]
pub struct Dataset {
    pub path: PathBuf,
    pub sha256: String,
    pub items: Vec<Item>,
}

/// Loads a JSONL dataset. Duplicate or missing ids are errors: an item that
/// cannot be matched to its prediction cannot be scored.
pub fn load_dataset(path: &Path) -> Result<Dataset> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let text = String::from_utf8(bytes.clone()).context("dataset is not UTF-8")?;
    let mut items = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = numbers::parse(line)
            .with_context(|| format!("{}:{}: not JSON", path.display(), i + 1))?;
        let id = id_key(v.get("id")).with_context(|| {
            format!(
                "{}:{}: missing string or number `id`",
                path.display(),
                i + 1
            )
        })?;
        let Some(expected) = v.get("expected") else {
            bail!("{}:{}: missing `expected`", path.display(), i + 1);
        };
        if !seen.insert(id.clone()) {
            bail!("{}:{}: duplicate id {id:?}", path.display(), i + 1);
        }
        let input = ["input", "prompt", "question"]
            .iter()
            .find_map(|k| v.get(*k))
            .cloned()
            .unwrap_or(Value::Null);
        let mut attributes = BTreeMap::new();
        if let Some(obj) = v.as_object() {
            for (k, val) in obj {
                if matches!(
                    k.as_str(),
                    "id" | "input" | "prompt" | "question" | "expected" | "metadata"
                ) {
                    continue;
                }
                if let Some(t) = scalar(val) {
                    attributes.insert(k.clone(), t);
                }
            }
            if let Some(meta) = obj.get("metadata").and_then(Value::as_object) {
                for (k, val) in meta {
                    if let Some(t) = scalar(val) {
                        attributes.entry(k.clone()).or_insert(t);
                    }
                }
            }
        }
        items.push(Item {
            id,
            input,
            expected: expected.clone(),
            attributes,
        });
    }
    Ok(Dataset {
        path: path.to_path_buf(),
        sha256: sha256_hex(&bytes),
        items,
    })
}

/// One prediction.
#[derive(Debug, Clone, Default)]
pub struct Prediction {
    pub output: Option<Value>,
    pub error: Option<String>,
    pub latency_ms: Option<f64>,
    pub cost_usd: Option<f64>,
    /// Why the answer ended, as the server said: `stop`, `length`, ….
    pub finish_reason: Option<String>,
}

/// Predictions by id, plus the file digest.
#[derive(Debug, Clone)]
pub struct Predictions {
    pub path: PathBuf,
    pub sha256: String,
    pub by_id: BTreeMap<String, Prediction>,
}

/// A quantity of a prediction, if it has one. `"9000"` or `-1` is none, and
/// to leave it out would make the rest look better (1.0.0-rc.6 audit).
fn amount(prediction: &Value, key: &str) -> Result<Option<f64>> {
    let v = match prediction.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let number = match v {
        Value::String(_) => None,
        v => as_number(v).and_then(|n| n.parse::<f64>().ok()),
    };
    match number.filter(|n| n.is_finite() && *n >= 0.0) {
        Some(n) => Ok(Some(n)),
        None => bail!(
            "`{key}` must be a number that is not negative, not {v}; leave it out, or write null, if it is not known"
        ),
    }
}

pub fn load_predictions(path: &Path) -> Result<Predictions> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let text = String::from_utf8(bytes.clone()).context("predictions are not UTF-8")?;
    let mut by_id = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = numbers::parse(line)
            .with_context(|| format!("{}:{}: not JSON", path.display(), i + 1))?;
        let id = id_key(v.get("id"))
            .with_context(|| format!("{}:{}: missing `id`", path.display(), i + 1))?;
        let at = || format!("{}:{}", path.display(), i + 1);
        let p = Prediction {
            output: v.get("output").cloned(),
            error: v.get("error").and_then(|e| match e {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            }),
            latency_ms: amount(&v, "latency_ms").with_context(at)?,
            cost_usd: amount(&v, "cost_usd").with_context(at)?,
            finish_reason: v
                .get("finish_reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        };
        if by_id.insert(id.clone(), p).is_some() {
            bail!(
                "{}:{}: duplicate prediction for id {id:?}",
                path.display(),
                i + 1
            );
        }
    }
    Ok(Predictions {
        path: path.to_path_buf(),
        sha256: sha256_hex(&bytes),
        by_id,
    })
}

/// Runs a user-supplied runner: `sh -c CMD` (see `runner::shell_command` for Windows) with `CODEPROOF_DATASET` and
/// `CODEPROOF_PREDICTIONS` set. The runner must write prediction lines to
/// `CODEPROOF_PREDICTIONS`. Returns the exit status success flag.
pub fn run_runner(cmd: &str, dataset: &Path, predictions: &Path) -> Result<bool> {
    let status = crate::runner::shell_command(cmd)
        .env("CODEPROOF_DATASET", dataset)
        .env("CODEPROOF_PREDICTIONS", predictions)
        .status()
        .with_context(|| format!("failed to start runner `{cmd}`"))?;
    Ok(status.success())
}

/// Per-item outcome: `Some(true/false)` scored, `None` errored or missing.
fn outcomes(
    ds: &Dataset,
    preds: &Predictions,
    scorer: Scorer,
    tolerance: f64,
) -> Vec<Option<bool>> {
    ds.items
        .iter()
        .map(|it| {
            let p = preds.by_id.get(&it.id)?;
            if p.error.is_some() {
                return None;
            }
            let out = p.output.as_ref()?;
            Some(scorer.score(&it.expected, out, tolerance))
        })
        .collect()
}

/// What to say of answers of `who` that the length limit or a content filter
/// cut off. They are what the model gave, so they are scored as they are; but
/// a limit that is too low is no fault of the model, and one that a baseline
/// had makes the candidate look better.
fn cut_off(ds: &Dataset, preds: &Predictions, who: &str) -> Option<(usize, String)> {
    let ended = |why: &[&str]| {
        let answers = ds.items.iter().filter_map(|it| preds.by_id.get(&it.id));
        let ended = answers.filter(|p| p.error.is_none() && p.output.is_some());
        ended
            .filter_map(|p| p.finish_reason.as_deref())
            .filter(|r| why.contains(r))
            .count()
    };
    let (length, filter) = (ended(&["length", "max_tokens"]), ended(&["content_filter"]));
    (length + filter > 0).then(|| {
        let text = format!(
            "{} answer(s){who} were cut off ({length} by the length limit, {filter} by a content filter) and are scored as they are",
            length + filter
        );
        (length + filter, text)
    })
}

/// Model identity and task.
#[derive(Debug, Clone, Default)]
pub struct ModelInfo {
    pub name: String,
    pub version: Option<String>,
    /// `sha256:<hex>` of the weights or a manifest naming them.
    pub digest: Option<String>,
    pub provider: Option<String>,
    /// `owned`, `confidential` or `external`.
    pub location: Option<String>,
    pub task: String,
    pub split: Option<String>,
}

/// The acceptance threshold for a single-model evaluation.
#[derive(Debug, Clone, Copy)]
pub struct Threshold {
    pub min_score: f64,
    pub min_samples: usize,
}

/// The Intelligence OS §7.1 verdict rule: pass iff `n ≥ min_samples` and
/// the interval's lower bound clears `min_score`; fail iff its upper bound
/// is below; otherwise inconclusive.
pub fn threshold_verdict(lo: f64, hi: f64, n: usize, t: Threshold) -> CheckVerdict {
    if hi < t.min_score {
        CheckVerdict::Fail
    } else if n >= t.min_samples && lo >= t.min_score {
        CheckVerdict::Pass
    } else {
        CheckVerdict::Inconclusive
    }
}

/// Options for [`evaluate_model`].
#[derive(Debug, Clone)]
pub struct ModelEvalOptions {
    pub scorer: Scorer,
    pub tolerance: f64,
    pub confidence: f64,
    pub threshold: Option<Threshold>,
    /// False when a runner exited non-zero: the result is then inconclusive.
    pub runner_completed: bool,
}

impl Default for ModelEvalOptions {
    fn default() -> Self {
        Self {
            scorer: Scorer::Exact,
            tolerance: 0.0,
            confidence: 0.95,
            threshold: None,
            runner_completed: true,
        }
    }
}

fn model_subject(m: &ModelInfo) -> Subject {
    Subject {
        kind: SubjectKind::Model,
        name: m.name.clone(),
        version: m.version.clone(),
        digest: m.digest.clone(),
    }
}

fn model_attrs(mut c: Check, m: &ModelInfo, ds: &Dataset) -> Check {
    c = c
        .attr("task", m.task.clone())
        .attr("dataset_path", ds.path.to_string_lossy().into_owned())
        .attr("higher_is_better", "true");
    if let Some(s) = &m.split {
        c = c.attr("split", s.clone());
    }
    if let Some(p) = &m.provider {
        c = c.attr("model_provider", p.clone());
    }
    if let Some(l) = &m.location {
        c = c.attr("model_location", l.clone());
    }
    c
}

/// Scores one model's predictions. Produces a `statistical` check
/// `model.<metric>` with a Wilson estimate, and `observed` checks for latency
/// and cost when the predictions carry them.
pub fn evaluate_model(
    model: &ModelInfo,
    ds: &Dataset,
    preds: &Predictions,
    opts: &ModelEvalOptions,
) -> AcceptanceReport {
    let metric = opts.scorer.metric_name();
    let outs = outcomes(ds, preds, opts.scorer, opts.tolerance);
    let n = outs.len();
    let successes = outs.iter().filter(|o| **o == Some(true)).count();
    let errors = outs.iter().filter(|o| o.is_none()).count();
    let unknown_ids = preds
        .by_id
        .keys()
        .filter(|id| !ds.items.iter().any(|it| &it.id == *id))
        .count();
    let (lo, hi) = wilson_interval(successes, n, opts.confidence);
    let score = if n == 0 {
        0.0
    } else {
        successes as f64 / n as f64
    };

    let mut c = Check::new(
        format!("model.{metric}"),
        format!("{} {metric} on {}", model.name, model.task),
        EvidenceKind::Statistical,
    )
    .measure("n", n as f64)
    .measure("successes", successes as f64)
    .measure("errors", errors as f64)
    .measure("score", score);
    c.estimate = Some(Estimate {
        metric: metric.into(),
        value: score,
        lower: lo,
        upper: hi,
        confidence: opts.confidence,
        n,
        trials: 1,
        method: "wilson".into(),
        dataset_digest: Some(format!("sha256:{}", ds.sha256)),
    });
    c = model_attrs(c, model, ds);
    c.evidence = vec![
        ds.path.to_string_lossy().into_owned(),
        preds.path.to_string_lossy().into_owned(),
    ];

    let verdict = if n == 0 {
        c = c.reason("the dataset has no items");
        CheckVerdict::Inconclusive
    } else if !opts.runner_completed {
        c = c.reason("the runner did not complete; predictions may be partial");
        CheckVerdict::Inconclusive
    } else if let Some(t) = opts.threshold {
        c = c
            .measure("threshold_min_score", t.min_score)
            .measure("threshold_min_samples", t.min_samples as f64);
        let v = threshold_verdict(lo, hi, n, t);
        c = c.reason(format!(
            "{metric} {score:.3} [{lo:.3}, {hi:.3}] at {}% vs ≥ {} with n={n} (min {})",
            percent(opts.confidence),
            t.min_score,
            t.min_samples
        ));
        v
    } else {
        // No threshold: the release policy decides.
        CheckVerdict::Info
    };
    c = c.verdict(verdict);
    if errors > 0 {
        c = c.reason(format!(
            "{errors} item(s) had no prediction or an error; counted as failures"
        ));
    }
    if unknown_ids > 0 {
        c = c.reason(format!(
            "{unknown_ids} prediction(s) name ids that are not in the dataset and were ignored"
        ));
    }
    if let Some((cut, why)) = cut_off(ds, preds, "") {
        c = c.measure("cut_off", cut as f64);
        c = c.reason(format!("{}{why}", crate::limitations::MARK));
    }

    let mut checks = vec![c];

    let recorded = |of: fn(&Prediction) -> Option<f64>| -> Vec<f64> {
        let items = ds.items.iter();
        items
            .filter_map(|it| of(preds.by_id.get(&it.id)?))
            .collect()
    };
    // Of all items, or it says nothing of the evaluation: a request that ran
    // into its timeout is the one without a latency (1.0.0-rc.6 audit). The
    // gate takes no figure of such a check. That a failed request has none
    // is no fault in the predictions, though, and by itself no reason to
    // leave the evaluation open (1.0.0-rc.7 review).
    let complete = |c: Check, have: usize, what: &str, of: fn(&Prediction) -> Option<f64>| {
        let mut c = c
            .measure("n", have as f64)
            .measure("samples", have as f64)
            .measure("missing", (n - have) as f64)
            .verdict(CheckVerdict::Info);
        let without = |it: &&Item| preds.by_id.get(&it.id).and_then(of).is_none();
        let items = ds.items.iter().zip(&outs);
        let answered = items.filter(|(it, o)| without(it) && o.is_some()).count();
        let failed = n - have - answered;
        if failed > 0 {
            c = c.reason(format!(
                "{failed} of {n} item(s) failed and have no {what}: the figures are of the others only, and a rule on them stays unresolved"
            ));
        }
        if answered > 0 {
            c = c.verdict(CheckVerdict::Inconclusive).reason(format!(
                "{answered} of {n} item(s) have an answer and no {what}: the figures are of the others only; record it for every item"
            ));
        }
        c
    };
    let lat = recorded(|p| p.latency_ms);
    if !lat.is_empty() {
        let c = Check::new(
            "model.latency",
            "Latency per request",
            EvidenceKind::Observed,
        )
        .measure("p50_ms", quantile(&lat, 0.50))
        .measure("p95_ms", quantile(&lat, 0.95))
        .measure("p99_ms", quantile(&lat, 0.99));
        checks.push(complete(c, lat.len(), "`latency_ms`", |p| p.latency_ms));
    }
    let costs = recorded(|p| p.cost_usd);
    if !costs.is_empty() {
        let total: f64 = costs.iter().sum();
        let mut cost = Check::new("model.cost", "Cost", EvidenceKind::Observed)
            .measure("usd_total", total)
            .measure("usd_per_request", total / costs.len() as f64);
        // The cost of some of the requests says nothing of all successes.
        if successes > 0 && costs.len() == n {
            cost = cost.measure("usd_per_success", total / successes as f64);
        }
        checks.push(complete(cost, costs.len(), "`cost_usd`", |p| p.cost_usd));
    }

    let mut report = AcceptanceReport::new(model_subject(model), checks);
    report.sources = vec![
        SourceRef {
            kind: "dataset".into(),
            path: ds.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", ds.sha256),
        },
        SourceRef {
            kind: "predictions".into(),
            path: preds.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", preds.sha256),
        },
    ];
    report.limitations = vec![format!(
        "{metric} is measured on {n} item(s) of this dataset; it does not show behaviour on inputs outside it"
    )];
    report
}

/// Options for [`slice_checks`].
#[derive(Debug, Clone)]
pub struct SliceOptions {
    /// Item attributes to group by, one family of slices per field.
    pub fields: Vec<String>,
    /// A slice with fewer items cannot support a worst-slice verdict.
    pub min_slice_n: usize,
}

/// The slice value of an item that lacks the field.
pub const MISSING_SLICE: &str = "(missing)";

/// The check-id form of a slice field or value. Injective: letters, digits
/// and `-` are kept and every other byte becomes `_xx` (its hex), so
/// `us.east` (`us_2eeast`) and `us_east` (`us_5feast`) stay distinct.
pub fn slice_id(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("_{b:02x}"));
        }
    }
    out
}

/// The check-id form of the slice of items that lack the field; no value
/// encodes to it.
pub const MISSING_SLICE_ID: &str = "_missing";

/// Per-slice evaluation: for each field, one `statistical` check per value
/// (`model.<metric>.slice.<field>.<value>`) with its own Wilson interval,
/// and a worst-slice gate (`model.<metric>.worst_slice.<field>`) that
/// carries the estimate of the slice with the lowest lower bound.
///
/// The worst-slice gate passes only when every slice has at least
/// `min_slice_n` items and clears the threshold; it fails when any slice's
/// whole interval is below it; anything else is inconclusive. Without a
/// threshold it is `info` and the release policy decides. The per-slice
/// checks are separate comparisons: a policy over many of them should set
/// `multiplicity`.
pub fn slice_checks(
    model: &ModelInfo,
    ds: &Dataset,
    preds: &Predictions,
    opts: &ModelEvalOptions,
    slices: &SliceOptions,
) -> Vec<Check> {
    let metric = opts.scorer.metric_name();
    let outs = outcomes(ds, preds, opts.scorer, opts.tolerance);
    let mut checks = Vec::new();
    for field in &slices.fields {
        // `None` is the items without the field, kept apart from a real
        // value that happens to read "(missing)".
        let mut groups: BTreeMap<Option<String>, (usize, usize, usize)> = BTreeMap::new();
        for (it, o) in ds.items.iter().zip(&outs) {
            let key = it.attributes.get(field).cloned();
            let g = groups.entry(key).or_default();
            g.1 += 1;
            if *o == Some(true) {
                g.0 += 1;
            }
            g.2 += usize::from(o.is_none());
        }
        // A misspelt field, or one the dataset renamed: the one slice is then
        // the whole dataset, which says nothing about any part of it.
        let unknown = groups
            .keys()
            .all(Option::is_none)
            .then(|| format!("no item of the dataset has a field {field:?} to slice by"));
        let mut worst: Option<(String, Estimate, usize)> = None;
        let mut small = Vec::new();
        let mut any_fail = false;
        let mut all_pass = true;
        let field_id = slice_id(field);
        for (key, (s, n, errors)) in &groups {
            let value = key.as_deref().unwrap_or(MISSING_SLICE);
            let value_id = key
                .as_deref()
                .map_or_else(|| MISSING_SLICE_ID.to_string(), slice_id);
            let (lo, hi) = wilson_interval(*s, *n, opts.confidence);
            let score = *s as f64 / *n as f64;
            let est = Estimate {
                metric: metric.into(),
                value: score,
                lower: lo,
                upper: hi,
                confidence: opts.confidence,
                n: *n,
                trials: 1,
                method: "wilson".into(),
                dataset_digest: Some(format!("sha256:{}", ds.sha256)),
            };
            let mut c = Check::new(
                format!("model.{metric}.slice.{field_id}.{value_id}"),
                format!("{} {metric} where {field} = {value}", model.name),
                EvidenceKind::Statistical,
            )
            .measure("n", *n as f64)
            .measure("successes", *s as f64)
            .measure("errors", *errors as f64)
            .measure("score", score)
            .attr("slice_field", field.clone())
            .attr("slice_value", value.to_string());
            let v = if !opts.runner_completed {
                c = c.reason("the runner did not complete; predictions may be partial");
                CheckVerdict::Inconclusive
            } else if let Some(why) = &unknown {
                c = c.reason(why.clone());
                CheckVerdict::Inconclusive
            } else if *n < slices.min_slice_n {
                small.push(format!("{value} (n={n})"));
                all_pass = false;
                c = c.reason(format!(
                    "slice has {n} item(s), below the minimum {}",
                    slices.min_slice_n
                ));
                match opts.threshold {
                    Some(t) if hi < t.min_score => CheckVerdict::Fail,
                    _ => CheckVerdict::Inconclusive,
                }
            } else if let Some(t) = opts.threshold {
                threshold_verdict(lo, hi, *n, t)
            } else {
                CheckVerdict::Info
            };
            any_fail |= v == CheckVerdict::Fail;
            all_pass &= v == CheckVerdict::Pass;
            c = c
                .reason(format!(
                    "{metric} {score:.3} [{lo:.3}, {hi:.3}] at {}%, n={n}",
                    percent(opts.confidence)
                ))
                .verdict(v);
            c.estimate = Some(est.clone());
            if worst.as_ref().is_none_or(|(_, w, _)| est.lower < w.lower) {
                worst = Some((value.to_string(), est, *errors));
            }
            checks.push(model_attrs(c, model, ds));
        }
        let Some((wv, west, errors)) = worst else {
            continue;
        };
        let mut g = Check::new(
            format!("model.{metric}.worst_slice.{field_id}"),
            format!("{} worst slice of {metric} by {field}", model.name),
            EvidenceKind::Statistical,
        )
        .measure("slices", groups.len() as f64)
        .measure("min_slice_n", slices.min_slice_n as f64)
        .measure("errors", errors as f64)
        .attr("slice_field", field.clone())
        .attr("worst_slice", wv.clone())
        .reason(format!(
            "worst slice {field} = {wv}: {metric} {:.3} [{:.3}, {:.3}], n={}",
            west.value, west.lower, west.upper, west.n
        ));
        if !small.is_empty() {
            g = g.reason(format!(
                "slice(s) below the minimum n={}: {}",
                slices.min_slice_n,
                small.join(", ")
            ));
        }
        let v = if !opts.runner_completed {
            g = g.reason("the runner did not complete; predictions may be partial");
            CheckVerdict::Inconclusive
        } else if let Some(why) = unknown {
            g = g.reason(why);
            CheckVerdict::Inconclusive
        } else if any_fail {
            CheckVerdict::Fail
        } else if opts.threshold.is_none() {
            if small.is_empty() {
                CheckVerdict::Info
            } else {
                CheckVerdict::Inconclusive
            }
        } else if all_pass {
            CheckVerdict::Pass
        } else {
            CheckVerdict::Inconclusive
        };
        g = g.verdict(v);
        g.estimate = Some(west);
        checks.push(model_attrs(g, model, ds));
    }
    checks
}

/// Options for [`compare_models`].
#[derive(Debug, Clone)]
pub struct CompareOptions {
    pub scorer: Scorer,
    pub tolerance: f64,
    pub confidence: f64,
    /// Largest drop in score (candidate − baseline) that is acceptable, e.g.
    /// 0.02. `None` leaves the decision to the release policy.
    pub max_regression: Option<f64>,
    /// No effect since 1.0.0-rc.11: no interval of a comparison is resampled.
    pub bootstrap_iterations: usize,
    /// No effect, as above.
    pub seed: u64,
    /// Fewest paired items that can support a PASS or FAIL; below it the
    /// comparison is INCONCLUSIVE.
    pub min_samples: usize,
    /// Below this many discordant pairs the wider interval of
    /// [`paired_difference_exact_interval`] is used, which needs no estimate
    /// of how often the two models differ. Never by default since 1.0.0-rc.11:
    /// where the interval changes, one more loss can make a PASS.
    pub min_discordant: usize,
}

impl Default for CompareOptions {
    fn default() -> Self {
        Self {
            scorer: Scorer::Exact,
            tolerance: 0.0,
            confidence: 0.95,
            max_regression: None,
            bootstrap_iterations: 10_000,
            seed: 0x000c_0de9_f00f,
            min_samples: 30,
            min_discordant: 0,
        }
    }
}

/// What the method of an interval says beside its name where errors of the
/// baseline are in it ([`compare_models`], [`crate::accept::monitor`]).
pub(crate) const ERRORS_EITHER_WAY: &str = ", baseline errors either way";

/// Candidate versus baseline on the same items. An error of the candidate
/// counts as its failure. What the baseline would have answered where it
/// reports an error is not known, and to count that as a failure too made a
/// candidate look better the more often the baseline had failed (1.0.0-rc.11
/// audit). So the lower bound takes each such answer as right and the upper
/// one as wrong: a pass and a fail hold whatever it would have been, and the
/// difference itself is that of the other items. A dataset item that either
/// prediction file does not cover at all makes the comparison INCONCLUSIVE:
/// the two models were not scored on the same items. The check
/// `model.regression.<metric>` carries the interval of the difference
/// ([`paired_difference_interval`], or [`paired_difference_exact_interval`]
/// where `min_discordant` asks for it) and the exact McNemar p-value.
pub fn compare_models(
    candidate: &ModelInfo,
    ds: &Dataset,
    cand: &Predictions,
    base: &Predictions,
    baseline_name: &str,
    opts: &CompareOptions,
) -> AcceptanceReport {
    let metric = opts.scorer.metric_name();
    let c_out = outcomes(ds, cand, opts.scorer, opts.tolerance);
    let b_out = outcomes(ds, base, opts.scorer, opts.tolerance);
    let n = c_out.len();
    let right = |out: &[Option<bool>]| out.iter().filter(|o| **o == Some(true)).count();
    let pairs = || c_out.iter().map(|o| *o == Some(true)).zip(&b_out);
    let count = |cand: bool, base: Option<bool>| pairs().filter(|p| *p == (cand, &base)).count();
    // b: baseline right, candidate wrong; c: candidate right, baseline wrong.
    let b = count(false, Some(true));
    let c = count(true, Some(false));
    // Without an answer of the baseline: the candidate wrong, and right.
    let (or_b, or_c) = (count(false, None), count(true, None));
    let unanswered = or_b + or_c;
    // A line that carries neither an output nor an error says nothing about
    // the item: it is as missing as an absent line.
    let missing = |p: &Predictions| -> Vec<&str> {
        ds.items
            .iter()
            .filter(|it| {
                p.by_id.get(&it.id).is_none_or(|x| {
                    x.error.is_none() && x.output.as_ref().is_none_or(Value::is_null)
                })
            })
            .map(|it| it.id.as_str())
            .collect()
    };
    // Pairs both models actually answered (no error on either side).
    let scored = c_out
        .iter()
        .zip(&b_out)
        .filter(|(c, b)| c.is_some() && b.is_some())
        .count();
    let cand_missing = missing(cand);
    let base_missing = missing(base);
    let exact = b + c < opts.min_discordant;
    let interval = |b: usize, c: usize| {
        if exact {
            paired_difference_exact_interval(b, c, n, opts.confidence)
        } else {
            paired_difference_interval(b, c, n, opts.confidence)
        }
    };
    let (delta, mut lo, mut hi) = interval(b, c);
    if unanswered > 0 {
        lo = interval(b + or_b, c).1;
        hi = interval(b, c + or_c).2;
    }
    let p = mcnemar_exact_p(b, c);
    let share = |k: usize| if n == 0 { 0.0 } else { k as f64 / n as f64 };
    let (base_score, cand_score) = (share(right(&b_out)), share(right(&c_out)));

    let mut check = Check::new(
        format!("model.regression.{metric}"),
        format!(
            "{} vs {baseline_name}: change in {metric} on {}",
            candidate.name, candidate.task
        ),
        EvidenceKind::Statistical,
    )
    .measure("n", n as f64)
    .measure("baseline_score", base_score)
    .measure("candidate_score", cand_score)
    .measure("baseline_only_correct", b as f64)
    .measure("candidate_only_correct", c as f64)
    .measure("mcnemar_p", p)
    .measure(
        "candidate_errors",
        c_out.iter().filter(|o| o.is_none()).count() as f64,
    )
    .measure("baseline_errors", unanswered as f64)
    .measure("candidate_missing", cand_missing.len() as f64)
    .measure("baseline_missing", base_missing.len() as f64)
    .measure("min_samples", opts.min_samples as f64)
    .measure("scored_pairs", scored as f64)
    .attr("baseline", baseline_name.to_string());
    check.estimate = Some(Estimate {
        metric: format!("delta_{metric}"),
        value: delta,
        lower: lo,
        upper: hi,
        confidence: opts.confidence,
        n,
        trials: 1,
        method: format!(
            "{}{}",
            if exact {
                "exact-paired-clopper-pearson"
            } else {
                "exact-paired-restricted-estimate"
            },
            if unanswered > 0 {
                ERRORS_EITHER_WAY
            } else {
                ""
            }
        ),
        dataset_digest: Some(format!("sha256:{}", ds.sha256)),
    });
    if exact && n > 0 {
        check = check.reason(format!(
            "{} discordant pair(s), fewer than the {} asked for: the wider interval is used, which does not estimate how often the models differ",
            b + c,
            opts.min_discordant
        ));
    }
    check = model_attrs(check, candidate, ds);
    let coverage = |who: &str, ids: &[&str]| {
        let shown: Vec<&str> = ids.iter().take(5).copied().collect();
        format!(
            "the {who} predictions do not cover {} dataset item(s) (e.g. {}): the models were not scored on the same items",
            ids.len(),
            shown.join(", ")
        )
    };
    let defects = check
        .estimate
        .as_ref()
        .map(Estimate::defects)
        .unwrap_or_default();
    let either_way = (unanswered > 0).then(|| {
        format!(
            "the baseline did not answer {unanswered} of {n} item(s): the lower bound takes it to have been right on them, the upper bound wrong"
        )
    });
    let verdict = if n == 0 {
        check = check.reason("the dataset has no items");
        CheckVerdict::Inconclusive
    } else if !cand_missing.is_empty() || !base_missing.is_empty() {
        if !cand_missing.is_empty() {
            check = check.reason(coverage("candidate", &cand_missing));
        }
        if !base_missing.is_empty() {
            check = check.reason(coverage("baseline", &base_missing));
        }
        CheckVerdict::Inconclusive
    } else if n < opts.min_samples {
        check = check.reason(format!(
            "{n} paired item(s) is below the minimum of {}: too few to decide",
            opts.min_samples
        ));
        CheckVerdict::Inconclusive
    } else if scored < opts.min_samples {
        check = check.reason(format!(
            "only {scored} item(s) were answered without error by both models, below the minimum of {}: errors on one side cannot show how the models compare",
            opts.min_samples
        ));
        CheckVerdict::Inconclusive
    } else if !defects.is_empty() {
        check = check.reason(format!("unusable interval: {}", defects.join("; ")));
        CheckVerdict::Inconclusive
    } else if let Some(r) = opts.max_regression {
        let verdict = if lo >= -r {
            CheckVerdict::Pass
        } else if hi < -r {
            CheckVerdict::Fail
        } else {
            CheckVerdict::Inconclusive
        };
        let mut why = format!(
            "Δ{metric} {delta:+.3} [{lo:+.3}, {hi:+.3}] at {}%, tolerated drop {r}; McNemar p={p:.3} ({b} vs {c} discordant pairs)",
            percent(opts.confidence)
        );
        if let Some(either_way) = &either_way {
            why = format!("{why}; {either_way}");
            if verdict == CheckVerdict::Inconclusive {
                why.push_str(". Run it again for these items");
            }
        }
        check = check.measure("max_regression", r).reason(why);
        verdict
    } else {
        if let Some(either_way) = either_way {
            check = check.reason(either_way);
        }
        CheckVerdict::Info
    };
    for (key, who, preds) in [
        ("candidate_cut_off", " of the candidate", cand),
        ("baseline_cut_off", " of the baseline", base),
    ] {
        if let Some((cut, why)) = cut_off(ds, preds, who) {
            check = check.measure(key, cut as f64);
            check = check.reason(format!("{}{why}", crate::limitations::MARK));
        }
    }
    check = check.verdict(verdict);

    let mut report = AcceptanceReport::new(model_subject(candidate), vec![check]);
    report.sources = vec![
        SourceRef {
            kind: "dataset".into(),
            path: ds.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", ds.sha256),
        },
        SourceRef {
            kind: "predictions".into(),
            path: cand.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", cand.sha256),
        },
        SourceRef {
            kind: "baseline_predictions".into(),
            path: base.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", base.sha256),
        },
    ];
    report.limitations = vec![
        "the comparison covers this dataset only; a difference within the interval is not evidence of equivalence".into(),
    ];
    if cand.sha256 == base.sha256 {
        report.limitations.push(
            "the predictions of both models are the same, byte for byte: if one file is a copy, or was given twice by mistake, nothing was compared".into(),
        );
    }
    report
}

/// Options for [`evaluate_trials`].
#[derive(Debug, Clone)]
pub struct TrialOptions {
    pub scorer: Scorer,
    pub tolerance: f64,
    pub confidence: f64,
    pub threshold: Option<Threshold>,
    pub seed: u64,
    pub iterations: usize,
}

impl Default for TrialOptions {
    fn default() -> Self {
        Self {
            scorer: Scorer::Exact,
            tolerance: 0.0,
            confidence: 0.95,
            threshold: None,
            seed: 0x000c_0de9_f00f,
            iterations: 4000,
        }
    }
}

/// Scores repeated trials of the same model on the same dataset (one
/// predictions file per trial, e.g. different sampling seeds).
///
/// Trials of one item are not independent, so the unit is the item: each
/// item scores the share of its trials that succeeded, and the interval
/// resamples items (a clustered bootstrap). It is widened to at least the
/// Wilson interval over the items, so that it does not collapse to a point
/// when every item behaves the same way in every trial. At a level that the
/// resamples cannot resolve the exact interval takes their place. A missing or
/// errored prediction counts as a failed trial. Items whose outcome differs
/// between trials are reported as unstable.
pub fn evaluate_trials(
    model: &ModelInfo,
    ds: &Dataset,
    trials: &[Predictions],
    opts: &TrialOptions,
) -> AcceptanceReport {
    let metric = opts.scorer.metric_name();
    let t = trials.len();
    let per_trial: Vec<Vec<Option<bool>>> = trials
        .iter()
        .map(|p| outcomes(ds, p, opts.scorer, opts.tolerance))
        .collect();
    let n = ds.items.len();
    let mut item_means = Vec::with_capacity(n);
    let mut unstable = 0usize;
    for i in 0..n {
        let wins = per_trial.iter().filter(|o| o[i] == Some(true)).count();
        if wins != 0 && wins != t {
            unstable += 1;
        }
        item_means.push(if t == 0 { 0.0 } else { wins as f64 / t as f64 });
    }
    let score = if n == 0 {
        0.0
    } else {
        item_means.iter().sum::<f64>() / n as f64
    };
    let resolved = bootstrap_resolves(opts.confidence, opts.iterations);
    // Above the level that the resamples resolve, the exact interval for whole
    // items takes their place. It is a safe one: shares of trials vary less
    // than answers that are right or wrong (Hoeffding 1956).
    let (blo, bhi) = if resolved {
        bootstrap_mean_interval(&item_means, opts.confidence, opts.iterations, opts.seed)
    } else {
        let (least, most) = whole_items(score, n);
        let lower = clopper_pearson_interval(least, n, opts.confidence).0;
        (lower, clopper_pearson_interval(most, n, opts.confidence).1)
    };
    // Not of whole items: 92.5 of 100 rounded to 93 had a lower bound that
    // the measured share does not have (1.0.0-rc.9 audit).
    let (wlo, whi) = wilson_interval_of(score, n, opts.confidence);
    let (lo, hi) = (blo.min(wlo), bhi.max(whi));
    let trial_scores: Vec<f64> = per_trial
        .iter()
        .map(|o| {
            if n == 0 {
                0.0
            } else {
                o.iter().filter(|x| **x == Some(true)).count() as f64 / n as f64
            }
        })
        .collect();
    let errors: usize = per_trial
        .iter()
        .map(|o| o.iter().filter(|x| x.is_none()).count())
        .sum();

    let mut c = Check::new(
        format!("model.{metric}"),
        format!(
            "{} {metric} on {} over {t} trial(s)",
            model.name, model.task
        ),
        EvidenceKind::Statistical,
    )
    .measure("n", n as f64)
    .measure("trials", t as f64)
    .measure("score", score)
    .measure("errors", errors as f64)
    .measure("unstable_items", unstable as f64)
    .measure(
        "trial_score_min",
        trial_scores.iter().copied().fold(f64::INFINITY, f64::min),
    )
    .measure(
        "trial_score_max",
        trial_scores
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max),
    )
    .attr("seed", format!("{:#x}", opts.seed));
    c.estimate = Some(Estimate {
        metric: metric.into(),
        value: score,
        lower: lo,
        upper: hi,
        confidence: opts.confidence,
        n,
        trials: t,
        method: if resolved {
            "clustered-bootstrap+wilson".into()
        } else {
            "clopper-pearson-of-items+wilson".into()
        },
        dataset_digest: Some(format!("sha256:{}", ds.sha256)),
    });
    c = model_attrs(c, model, ds);
    c.evidence = trials
        .iter()
        .map(|p| p.path.to_string_lossy().into_owned())
        .collect();
    if !resolved && n > 0 {
        c = c.reason(format!(
            "{} resamples cannot resolve a level of {}%, so the exact interval is used and the seed has no effect",
            opts.iterations,
            percent(opts.confidence)
        ));
    }
    if unstable > 0 {
        c = c.reason(format!(
            "{unstable} of {n} item(s) gave different outcomes across trials"
        ));
    }
    let cut = trials.iter().filter_map(|p| cut_off(ds, p, ""));
    let cut: usize = cut.map(|(n, _)| n).sum();
    if cut > 0 {
        c = c.measure("cut_off", cut as f64).reason(format!(
            "{}{cut} answer(s) over all trials were cut off by the length limit or a content filter and are scored as they are",
            crate::limitations::MARK
        ));
    }
    let verdict = if t < 2 {
        c = c.reason("repeated-trial evaluation needs at least 2 trials");
        CheckVerdict::Inconclusive
    } else {
        match opts.threshold {
            Some(th) => threshold_verdict(lo, hi, n, th),
            None => CheckVerdict::Info,
        }
    };
    let mut report = AcceptanceReport::new(model_subject(model), vec![c.verdict(verdict)]);
    report.sources.push(SourceRef {
        kind: "dataset".into(),
        path: ds.path.to_string_lossy().into_owned(),
        digest: format!("sha256:{}", ds.sha256),
    });
    for p in trials {
        report.sources.push(SourceRef {
            kind: "predictions".into(),
            path: p.path.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", p.sha256),
        });
    }
    report.limitations = vec![
        "The interval resamples items: trials of one item are not counted as independent samples"
            .into(),
    ];
    report.limitations.extend(same_predictions(trials));
    report.refresh_verdict();
    report
}

/// What to say of predictions that are the same, byte for byte, in several
/// trials. That is what a model without randomness gives, and what a copy of
/// one file gives, so it is no error.
pub fn same_predictions(trials: &[Predictions]) -> Option<String> {
    let mut files: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for p in trials {
        let of = files.entry(&p.sha256).or_default();
        of.push(p.path.display().to_string());
    }
    let same: Vec<String> = files
        .into_values()
        .filter(|f| f.len() > 1)
        .map(|f| f.join(" = "))
        .collect();
    (!same.is_empty()).then(|| {
        format!(
            "predictions files of several trials are the same, byte for byte: {}. If one is a copy, it is no trial of its own: leave it out, or run the model again",
            same.join("; ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scorers() {
        assert!(Scorer::Exact.score(&json!("a"), &json!("a"), 0.0));
        assert!(!Scorer::Exact.score(&json!("a"), &json!("A"), 0.0));
        assert!(Scorer::Normalized.score(&json!(" Hello  World"), &json!("hello world"), 0.0));
        assert!(Scorer::Contains.score(&json!("paris"), &json!("It is Paris."), 0.0));
        assert!(Scorer::Json.score(&json!({"a": 1}), &json!("{\"a\": 1}"), 0.0));
        assert!(Scorer::Numeric.score(&json!(1.0), &json!("1.004"), 0.01));
        assert!(!Scorer::Numeric.score(&json!(1.0), &json!("x"), 0.01));
    }

    #[test]
    fn threshold_rule_matches_the_intelligence_os_spec() {
        let t = Threshold {
            min_score: 0.85,
            min_samples: 100,
        };
        assert_eq!(threshold_verdict(0.86, 0.92, 120, t), CheckVerdict::Pass);
        assert_eq!(
            threshold_verdict(0.78, 0.91, 120, t),
            CheckVerdict::Inconclusive
        );
        assert_eq!(threshold_verdict(0.70, 0.84, 120, t), CheckVerdict::Fail);
        assert_eq!(
            threshold_verdict(0.90, 0.99, 50, t),
            CheckVerdict::Inconclusive
        );
    }
}
