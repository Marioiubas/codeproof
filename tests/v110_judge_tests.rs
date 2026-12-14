//! v0.11 LLM-as-judge calibration against human labels, inter-rater
//! agreement and the review queue.

use codeproof::accept::eval::judge::{JudgeConfig, Label, calibrate};
use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict, EvidenceKind};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};

fn labels(rows: &[(&str, &str)], reviewer: Option<&str>) -> Vec<Label> {
    rows.iter()
        .map(|(id, l)| Label {
            id: id.to_string(),
            label: l.to_string(),
            reviewer: reviewer.map(String::from),
        })
        .collect()
}

fn cfg(min: Option<f64>) -> JudgeConfig {
    JudgeConfig {
        name: "rubric-v2".into(),
        model: Some("judge-model".into()),
        rubric_sha256: Some("ab".repeat(32)),
        prompt_sha256: None,
        pass_label: "pass".into(),
        min_agreement: min,
        min_calibration_n: None,
        confidence: None,
        human_labels_signed_by: None,
    }
}

/// 40 items; the judge labels all of them, humans label the first 30.
/// The judge disagrees with the humans on `wrong` of those.
fn data(wrong: usize) -> (Vec<Label>, Vec<Label>) {
    let truth: Vec<(String, &str)> = (0..40)
        .map(|i| (format!("i{i}"), if i % 3 == 0 { "fail" } else { "pass" }))
        .collect();
    let judge: Vec<Label> = truth
        .iter()
        .enumerate()
        .map(|(i, (id, l))| Label {
            id: id.clone(),
            label: if i < wrong {
                if *l == "pass" { "fail" } else { "pass" }.to_string()
            } else {
                l.to_string()
            },
            reviewer: None,
        })
        .collect();
    let human: Vec<Label> = truth[..30]
        .iter()
        .map(|(id, l)| Label {
            id: id.clone(),
            label: l.to_string(),
            reviewer: Some("r1".into()),
        })
        .collect();
    (judge, human)
}

fn check<'a>(r: &'a AcceptanceReport, id: &str) -> &'a codeproof::accept::evidence::Check {
    r.checks.iter().find(|c| c.id == id).unwrap()
}

fn policy() -> Policy {
    Policy::parse(
        r#"
[policy]
name = "judged"

[[rules]]
id = "judged-quality"
checks = "judge.rubric-v2.verdicts"
kinds = ["judgment"]
min_agreement = 0.6
metric = "pass_rate"
min = 0.5
"#,
    )
    .unwrap()
}

// @req(CP-38)
#[test]
fn calibrated_judge_counts_under_the_policy() {
    let (j, h) = data(1);
    let out = calibrate("assistant", &cfg(Some(0.6)), &j, "d1", &h, "d2").unwrap();
    let cal = check(&out.report, "judge.rubric-v2.calibration");
    assert_eq!(cal.kind, EvidenceKind::Judgment);
    assert_eq!(cal.verdict, CheckVerdict::Pass);
    assert_eq!(cal.measurements["n_calibration"], 30.0);
    assert!(cal.measurements["agreement_kappa"] > 0.9);
    assert_eq!(cal.attributes["rater"], "llm");
    assert_eq!(cal.attributes["rubric_sha256"], "ab".repeat(32));
    let v = check(&out.report, "judge.rubric-v2.verdicts");
    assert_eq!(v.measurements["n"], 40.0);
    // The one disagreement is queued for a human.
    assert_eq!(out.queue.len(), 1);
    assert_eq!(out.queue[0].reason, "judge disagrees with reviewers");
    let res = evaluate(&policy(), &[out.report]);
    let r = res.iter().find(|x| x.rule == "judged-quality").unwrap();
    assert_eq!(r.outcome, RuleOutcome::Satisfied, "{:?}", r.reasons);
}

// @req(CP-38)
#[test]
fn uncalibrated_judge_is_routed_to_humans() {
    let (j, h) = data(12);
    let out = calibrate("assistant", &cfg(Some(0.6)), &j, "d1", &h, "d2").unwrap();
    let cal = check(&out.report, "judge.rubric-v2.calibration");
    assert_eq!(cal.verdict, CheckVerdict::Inconclusive);
    assert!(cal.measurements["agreement_kappa"] < 0.6);
    assert_eq!(
        check(&out.report, "judge.rubric-v2.verdicts").verdict,
        CheckVerdict::Inconclusive
    );
    // 12 disagreements plus the 10 items no human labelled.
    assert_eq!(out.queue.len(), 22);
    assert_eq!(
        out.queue
            .iter()
            .filter(|q| q.human_labels.is_empty())
            .count(),
        10
    );
    let res = evaluate(&policy(), &[out.report]);
    let r = res.iter().find(|x| x.rule == "judged-quality").unwrap();
    assert_ne!(r.outcome, RuleOutcome::Satisfied);
}

// @req(CP-38)
#[test]
fn inter_rater_disagreement_is_measured_and_queued() {
    let j = labels(&[("a", "pass"), ("b", "fail"), ("c", "pass")], None);
    let mut h = labels(&[("a", "pass"), ("b", "fail"), ("c", "pass")], Some("r1"));
    h.extend(labels(
        &[("a", "pass"), ("b", "pass"), ("c", "pass")],
        Some("r2"),
    ));
    let out = calibrate("s", &cfg(None), &j, "d1", &h, "d2").unwrap();
    let ha = check(&out.report, "human.agreement");
    assert_eq!(ha.attributes["rater"], "human");
    assert_eq!(ha.measurements["n_items"], 3.0);
    assert!(ha.measurements["human_kappa"] < 1.0);
    assert!(
        out.queue
            .iter()
            .any(|q| q.id == "b" && q.reason == "reviewers disagree")
    );
    // Without a threshold the calibration is reported, not judged.
    assert_eq!(
        check(&out.report, "judge.rubric-v2.calibration").verdict,
        CheckVerdict::Info
    );
    // A small calibration set is flagged.
    assert!(
        check(&out.report, "judge.rubric-v2.calibration")
            .reasons
            .iter()
            .any(|r| r.contains("imprecise"))
    );
}

// @req(CP-38)
#[test]
fn duplicate_judge_labels_are_refused() {
    let j = labels(&[("a", "pass"), ("a", "fail")], None);
    assert!(calibrate("s", &cfg(None), &j, "d", &[], "d").is_err());
}
