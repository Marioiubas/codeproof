//! LLM-as-judge calibration and the human review queue.
//!
//! A judge's labels are `judgment` evidence. They count only as far as the
//! judge agrees with human reviewers on a calibration subset (Cohen's κ).
//! The release policy's `min_agreement` enforces that. This module:
//!
//! - measures judge–human agreement on the items both labelled;
//! - measures inter-rater agreement where two or more humans labelled the
//!   same item;
//! - summarises the judge's verdicts, carrying κ on that check so a policy
//!   rule over the verdicts can check it;
//! - builds a review queue: items where the judge and the humans disagree,
//!   items where the humans disagree, and, when the judge is below the
//!   agreement threshold, every item that no human has labelled.
//!
//! Human labels are read as given. When the caller supplies a verified
//! attestation (see [`crate::accept::attest`]) over the label file, the
//! report records the signing key; otherwise it says the labels are
//! unsigned and their provenance rests on the file's own custody.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use crate::accept::stats::{cohen_kappa, wilson_interval};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Label {
    pub id: String,
    pub label: String,
    pub reviewer: Option<String>,
}

fn id_of(v: &Value) -> Option<String> {
    match v.get("id")? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Reads `{"id", "label", "reviewer"?}` lines.
pub fn load_labels(path: &Path) -> Result<(Vec<Label>, String)> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let digest = sha256_hex(&raw);
    let mut out = Vec::new();
    let text =
        std::str::from_utf8(&raw).with_context(|| format!("{} is not UTF-8", path.display()))?;
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line)
            .with_context(|| format!("{}:{}: not JSON", path.display(), i + 1))?;
        let Some(id) = id_of(&v) else {
            bail!("{}:{}: missing id", path.display(), i + 1);
        };
        let label = match v.get("label") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Number(n)) => n.to_string(),
            _ => bail!("{}:{}: missing label", path.display(), i + 1),
        };
        out.push(Label {
            id,
            label,
            reviewer: v.get("reviewer").and_then(Value::as_str).map(String::from),
        });
    }
    Ok((out, digest))
}

#[derive(Debug, Clone, Default)]
pub struct JudgeConfig {
    pub name: String,
    pub model: Option<String>,
    pub rubric_sha256: Option<String>,
    pub prompt_sha256: Option<String>,
    /// The label that counts as a pass, for the pass rate.
    pub pass_label: String,
    /// Required judge–human κ; below it the judge's results go to humans.
    pub min_agreement: Option<f64>,
    /// Fewest calibration items (judge label plus a clear human majority)
    /// that can support a PASS; `None` means
    /// [`DEFAULT_MIN_CALIBRATION_N`].
    pub min_calibration_n: Option<usize>,
    /// Confidence level of the `pass_rate` interval; `None` means 0.95.
    pub confidence: Option<f64>,
    /// Set only after the caller verified an attestation over the human
    /// label file: `(key_id, signer)`.
    pub human_labels_signed_by: Option<(String, Option<String>)>,
}

/// Calibration items needed before κ can support a PASS. Below about 30
/// items κ is too imprecise to tell a usable judge from a lucky one.
pub const DEFAULT_MIN_CALIBRATION_N: usize = 30;

/// One review-queue item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueueItem {
    pub id: String,
    pub judge_label: Option<String>,
    pub human_labels: Vec<String>,
    pub reason: String,
}

pub struct JudgeOutcome {
    pub report: AcceptanceReport,
    pub queue: Vec<QueueItem>,
}

fn majority(labels: &[String]) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for l in labels {
        *counts.entry(l).or_default() += 1;
    }
    let max = *counts.values().max()?;
    let top: Vec<&str> = counts
        .iter()
        .filter(|(_, c)| **c == max)
        .map(|(l, _)| *l)
        .collect();
    (top.len() == 1).then(|| top[0].to_string())
}

pub fn calibrate(
    subject: &str,
    cfg: &JudgeConfig,
    judge: &[Label],
    judge_digest: &str,
    humans: &[Label],
    humans_digest: &str,
) -> Result<JudgeOutcome> {
    // Labels and reviewer names are compared case- and space-insensitively,
    // so "Pass", " pass" and "pass" are one label and "Alice" and "alice"
    // one reviewer.
    let norm = |s: &str| s.trim().to_lowercase();
    let normalise = |ls: &[Label]| -> Vec<Label> {
        ls.iter()
            .map(|l| Label {
                id: l.id.clone(),
                label: norm(&l.label),
                reviewer: l.reviewer.as_deref().map(norm).filter(|r| !r.is_empty()),
            })
            .collect()
    };
    let (judge, humans) = (&normalise(judge)[..], &normalise(humans)[..]);
    let pass_label = norm(&cfg.pass_label);
    let mut by_judge: BTreeMap<&str, &str> = BTreeMap::new();
    for l in judge {
        if by_judge.insert(&l.id, &l.label).is_some() {
            bail!("the judge labelled item {} twice", l.id);
        }
    }
    // One vote per named reviewer per item: a reviewer who labels the same
    // item twice must not count twice towards the majority. A reviewer who
    // gives the same item two different labels is an error in the label
    // file, not a disagreement between reviewers.
    let mut by_human: BTreeMap<&str, Vec<(Option<&str>, String)>> = BTreeMap::new();
    let mut duplicate_labels = 0usize;
    for l in humans {
        let votes = by_human.entry(&l.id).or_default();
        // An unnamed label cannot be told apart from a repeat by the same
        // unnamed reviewer, so identical unnamed labels on one item count once.
        if l.reviewer.is_none() && votes.iter().any(|(pr, pl)| pr.is_none() && *pl == l.label) {
            duplicate_labels += 1;
            continue;
        }
        if let Some(r) = l.reviewer.as_deref()
            && let Some((_, prev)) = votes.iter().find(|(pr, _)| *pr == Some(r))
        {
            if *prev != l.label {
                bail!(
                    "reviewer {r} gave item {} two different labels ({prev:?} and {:?})",
                    l.id,
                    l.label
                );
            }
            duplicate_labels += 1;
            continue;
        }
        votes.push((l.reviewer.as_deref(), l.label.clone()));
    }

    // Judge versus the human majority, on items with a clear majority.
    let mut pairs = Vec::new();
    let mut queue = Vec::new();
    let mut human_pairs = Vec::new();
    let mut unjudged = 0usize;
    let mut unlabelled = Vec::new();
    for (id, labels) in &by_human {
        let hl: Vec<String> = labels.iter().map(|(_, l)| l.clone()).collect();
        if labels.len() >= 2 {
            human_pairs.push((labels[0].1.clone(), labels[1].1.clone()));
        }
        let maj = majority(&hl);
        let jl = by_judge.get(id).map(|s| s.to_string());
        match (&maj, &jl) {
            (None, _) => queue.push(QueueItem {
                id: id.to_string(),
                judge_label: jl.clone(),
                human_labels: hl.clone(),
                reason: "reviewers disagree".into(),
            }),
            (Some(m), Some(j)) => {
                pairs.push((j.clone(), m.clone()));
                if m != j {
                    queue.push(QueueItem {
                        id: id.to_string(),
                        judge_label: jl.clone(),
                        human_labels: hl.clone(),
                        reason: "judge disagrees with reviewers".into(),
                    });
                }
            }
            (Some(m), None) => {
                unjudged += 1;
                unlabelled.push((String::new(), m.clone()));
            }
        }
    }
    // An item that the judge gave no label is one it did not agree on: left
    // out, a judge that fails on the hard items looks better than it is.
    let labelled_kappa = cohen_kappa(&pairs);
    let kappa = match labelled_kappa {
        Some(k) if unjudged > 0 => {
            let all = pairs.iter().cloned().chain(unlabelled);
            cohen_kappa(&all.collect::<Vec<_>>()).map(|a| a.min(k))
        }
        k => k,
    };
    let min_n = cfg.min_calibration_n.unwrap_or(DEFAULT_MIN_CALIBRATION_N);
    let human_classes: std::collections::BTreeSet<&str> =
        pairs.iter().map(|(_, h)| h.as_str()).collect();
    let too_few = pairs.len() < min_n;
    // The calibration must test the judge on both outcomes: at least one
    // human majority equal to the pass label and one that is not.
    // Each side needs a tenth of the minimum (at least one item): one odd
    // label among forty agreeing ones does not test the judge on it.
    let per_side = (min_n / 10).max(1);
    let human_pass = pairs.iter().filter(|(_, h)| *h == pass_label).count();
    let one_sided = human_pass < per_side || pairs.len() - human_pass < per_side;
    let adequate = !too_few && !one_sided;
    let raw_agreement = if pairs.is_empty() {
        None
    } else {
        let agreed = pairs.iter().filter(|(a, b)| a == b).count();
        Some(agreed as f64 / (pairs.len() + unjudged) as f64)
    };
    let below = match (cfg.min_agreement, kappa) {
        (Some(min), Some(k)) => k < min || too_few || one_sided,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if below {
        for (id, l) in &by_judge {
            if !by_human.contains_key(id) {
                queue.push(QueueItem {
                    id: id.to_string(),
                    judge_label: Some(l.to_string()),
                    human_labels: vec![],
                    reason: "judge is below the agreement threshold; needs a human label".into(),
                });
            }
        }
    }

    let prefix = format!("judge.{}", cfg.name);
    let tag = |c: Check| -> Check {
        let c = c
            .attr("rater", "llm")
            .attr("judge", cfg.name.clone())
            .attr("pass_label", cfg.pass_label.clone());
        let c = match &cfg.model {
            Some(m) => c.attr("judge_model", m.clone()),
            None => c.reason("no judge model recorded"),
        };
        let c = match &cfg.rubric_sha256 {
            Some(d) => c.attr("rubric_sha256", d.clone()),
            None => c.reason("no rubric digest recorded"),
        };
        match &cfg.prompt_sha256 {
            Some(d) => c.attr("prompt_sha256", d.clone()),
            None => c,
        }
    };

    let mut cal = tag(Check::new(
        format!("{prefix}.calibration"),
        format!(
            "Agreement of judge `{}` with human reviewers (Cohen's κ)",
            cfg.name
        ),
        EvidenceKind::Judgment,
    ))
    .measure("n_calibration", pairs.len() as f64)
    .measure("min_calibration_n", min_n as f64)
    .measure("human_label_classes", human_classes.len() as f64);
    if duplicate_labels > 0 {
        cal = cal
            .measure("duplicate_reviewer_labels", duplicate_labels as f64)
            .reason(format!(
                "{duplicate_labels} repeated label(s) from the same reviewer on the same item counted once"
            ));
    }
    cal = match &cfg.human_labels_signed_by {
        Some((key_id, signer)) => {
            cal = cal.attr("human_labels_key_id", key_id.clone()).reason(format!(
                "human label file signed by key {key_id}{}; the key holder vouches for the file, not for each reviewer named in it",
                signer.as_deref().map(|s| format!(" ({s})")).unwrap_or_default()
            ));
            match signer {
                Some(s) => cal.attr("human_labels_signer", s.clone()),
                None => cal,
            }
        }
        None => cal.reason("human labels are not signed; their provenance rests on the label file"),
    };
    if let Some(k) = kappa {
        cal = cal.measure("agreement_kappa", k);
    }
    if let Some(r) = raw_agreement {
        cal = cal.measure("raw_agreement", r);
    }
    if let Some(min) = cfg.min_agreement {
        cal = cal.measure("min_agreement", min);
    }
    if too_few {
        cal = cal.reason(format!(
            "only {} calibration item(s), below the minimum of {min_n}; κ is imprecise",
            pairs.len()
        ));
    }
    cal = match (cfg.min_agreement, kappa) {
        (None, _) => cal.verdict(CheckVerdict::Info),
        (Some(_), None) => cal
            .verdict(CheckVerdict::Inconclusive)
            .reason(if pairs.is_empty() {
                "no item was labelled by both the judge and a clear human majority"
            } else {
                "κ is undefined: every calibration item carries the same label, so the judge's ability to tell labels apart was never measured"
            }),
        (Some(min), Some(k)) if k < min => cal.verdict(CheckVerdict::Inconclusive).reason(format!(
            "κ={k:.3} is below {min}: the judge's results are routed to humans"
        )),
        (Some(_), Some(k)) if too_few => cal.verdict(CheckVerdict::Inconclusive).reason(format!(
            "κ={k:.3} cannot support the judge from so few items; its results are routed to humans"
        )),
        (Some(_), Some(k)) if one_sided => cal.verdict(CheckVerdict::Inconclusive).reason(format!(
            "κ={k:.3}, but the human majorities in the calibration set do not include both outcomes (the pass label and any other) at least {per_side} time(s) each: the judge was never really tested on one of them"
        )),
        (Some(min), Some(k)) => cal
            .verdict(CheckVerdict::Pass)
            .reason(format!("κ={k:.3} meets {min}")),
    };

    if unjudged > 0 {
        cal = cal.reason(format!(
            "{unjudged} item(s) that people labelled have no label of the judge and count as not agreed{}",
            labelled_kappa
                .map(|k| format!(" (κ={k:.3} without them)"))
                .unwrap_or_default()
        ));
    }

    let passes = judge.iter().filter(|l| l.label == pass_label).count();
    let mut verdicts = tag(Check::new(
        format!("{prefix}.verdicts"),
        format!("Verdicts of judge `{}`", cfg.name),
        EvidenceKind::Judgment,
    ))
    .measure("n", judge.len() as f64)
    .measure("passes", passes as f64);
    if !judge.is_empty() {
        let confidence = cfg.confidence.unwrap_or(0.95);
        let rate = passes as f64 / judge.len() as f64;
        let (lo, hi) = wilson_interval(passes, judge.len(), confidence);
        verdicts = verdicts.measure("pass_rate", rate);
        verdicts.estimate = Some(Estimate {
            metric: "pass_rate".into(),
            value: rate,
            lower: lo,
            upper: hi,
            confidence,
            n: judge.len(),
            trials: 1,
            method: "wilson".into(),
            dataset_digest: Some(format!("sha256:{judge_digest}")),
        });
    }
    // κ goes on the verdicts (where a policy's `min_agreement` reads it) only
    // when the calibration could support it: enough items, both outcomes.
    verdicts = verdicts
        .measure("n_calibration", pairs.len() as f64)
        .measure("min_calibration_n", min_n as f64);
    match kappa {
        Some(k) if adequate => verdicts = verdicts.measure("agreement_kappa", k),
        Some(_) => {
            verdicts = verdicts.reason(
                "judge agreement is not reported: the calibration set is too small or tests only one outcome",
            )
        }
        None => {}
    }
    verdicts = if below {
        verdicts
            .verdict(CheckVerdict::Inconclusive)
            .reason("the judge is below the agreement threshold; these verdicts need human review")
    } else {
        verdicts.verdict(CheckVerdict::Info)
    };

    let mut checks = vec![cal, verdicts];
    if !human_pairs.is_empty() {
        let hk = cohen_kappa(&human_pairs);
        let mut c = Check::new(
            "human.agreement",
            "Inter-rater agreement between the first two reviewers of each item (Cohen's κ)",
            EvidenceKind::Judgment,
        )
        .attr("rater", "human")
        .measure("n_items", human_pairs.len() as f64)
        .verdict(CheckVerdict::Info);
        if let Some(k) = hk {
            c = c.measure("human_kappa", k);
        }
        checks.push(c);
    }

    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: subject.to_string(),
            version: None,
            digest: None,
        },
        checks,
    );
    report.sources.push(SourceRef {
        kind: "judge-labels".into(),
        path: String::new(),
        digest: format!("sha256:{judge_digest}"),
    });
    report.sources.push(SourceRef {
        kind: "human-labels".into(),
        path: String::new(),
        digest: format!("sha256:{humans_digest}"),
    });
    if judge_digest == humans_digest {
        report.limitations.push(
            "the labels of the judge and of the people are the same, byte for byte: if one file is a copy of the other, the agreement says nothing".into(),
        );
    }
    report.refresh_verdict();
    queue.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(JudgeOutcome { report, queue })
}
