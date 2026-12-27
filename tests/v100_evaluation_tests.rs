//! v0.10 evaluation adapters: model scoring with Wilson intervals,
//! candidate-versus-baseline regression, agent trace contracts, dataset
//! integrity and contamination, and their Intelligence OS envelopes.

use codeproof::accept::eval::{agent, dataset, model};
use codeproof::accept::evidence::{CheckVerdict, EvidenceKind};
use codeproof::accept::intelos::{self, ExportOptions};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

fn write_jsonl(
    dir: &Path,
    name: &str,
    rows: impl IntoIterator<Item = serde_json::Value>,
) -> PathBuf {
    let p = dir.join(name);
    let mut f = std::fs::File::create(&p).unwrap();
    for r in rows {
        writeln!(f, "{r}").unwrap();
    }
    p
}

/// `n` items; the model gets the first `wrong` of them wrong.
fn model_files(dir: &Path, n: usize, wrong: usize, tag: &str) -> (PathBuf, PathBuf) {
    let ds = write_jsonl(
        dir,
        "ds.jsonl",
        (0..n).map(|i| json!({"id": i, "input": format!("q{i}"), "expected": format!("a{i}")})),
    );
    let preds = write_jsonl(
        dir,
        &format!("{tag}.jsonl"),
        (0..n).map(|i| {
            json!({"id": i, "output": if i < wrong { "x".to_string() } else { format!("a{i}") }})
        }),
    );
    (ds, preds)
}

fn info() -> model::ModelInfo {
    model::ModelInfo {
        name: "qwen-0.5b".into(),
        task: "order-extraction".into(),
        ..Default::default()
    }
}

fn eval(n: usize, wrong: usize, min_score: f64, min_samples: usize) -> CheckVerdict {
    let dir = tempfile::tempdir().unwrap();
    let (ds, preds) = model_files(dir.path(), n, wrong, "p");
    let r = model::evaluate_model(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&preds).unwrap(),
        &model::ModelEvalOptions {
            threshold: Some(model::Threshold {
                min_score,
                min_samples,
            }),
            ..Default::default()
        },
    );
    r.checks[0].verdict
}

// @req(CP-37)
#[test]
fn model_verdict_follows_the_interval_and_sample_size() {
    // 180/200 = 0.90, Wilson [0.851, 0.934]: clears 0.85.
    assert_eq!(eval(200, 20, 0.85, 100), CheckVerdict::Pass);
    // Same score on 40 items: the interval is too wide to clear 0.85.
    assert_eq!(eval(40, 4, 0.85, 30), CheckVerdict::Inconclusive);
    // Same score, enough width, but fewer samples than required.
    assert_eq!(eval(200, 20, 0.85, 300), CheckVerdict::Inconclusive);
    // 140/200 = 0.70, interval entirely below 0.85.
    assert_eq!(eval(200, 60, 0.85, 100), CheckVerdict::Fail);
}

// @req(CP-37)
#[test]
fn missing_and_errored_predictions_count_as_failures_and_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let ds = write_jsonl(
        dir.path(),
        "ds.jsonl",
        (0..4).map(|i| json!({"id": format!("k{i}"), "expected": i})),
    );
    let preds = write_jsonl(
        dir.path(),
        "p.jsonl",
        [
            json!({"id": "k0", "output": 0}),
            json!({"id": "k1", "output": 1}),
            json!({"id": "k2", "error": "timeout"}),
            json!({"id": "zz", "output": 9}),
        ],
    );
    let r = model::evaluate_model(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&preds).unwrap(),
        &model::ModelEvalOptions::default(),
    );
    let c = &r.checks[0];
    assert_eq!(c.kind, EvidenceKind::Statistical);
    assert_eq!(c.measurements["n"], 4.0);
    assert_eq!(c.measurements["successes"], 2.0);
    assert_eq!(c.measurements["errors"], 2.0);
    // No threshold: the check informs, the release policy decides.
    assert_eq!(c.verdict, CheckVerdict::Info);
    assert!(c.reasons.iter().any(|r| r.contains("not in the dataset")));
    assert_eq!(c.estimate.as_ref().unwrap().method, "wilson");
}

// @req(CP-37)
#[test]
fn duplicate_dataset_ids_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let ds = write_jsonl(
        dir.path(),
        "ds.jsonl",
        [
            json!({"id": 1, "expected": "a"}),
            json!({"id": 1, "expected": "b"}),
        ],
    );
    assert!(model::load_dataset(&ds).is_err());
}

fn compare(cand_wrong: usize, base_wrong: usize, max_regression: f64) -> CheckVerdict {
    let dir = tempfile::tempdir().unwrap();
    let (ds, cand) = model_files(dir.path(), 400, cand_wrong, "cand");
    let (_, base) = model_files(dir.path(), 400, base_wrong, "base");
    let r = model::compare_models(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&cand).unwrap(),
        &model::load_predictions(&base).unwrap(),
        "prod",
        &model::CompareOptions {
            max_regression: Some(max_regression),
            bootstrap_iterations: 2000,
            ..Default::default()
        },
    );
    r.checks[0].verdict
}

// @req(CP-37)
#[test]
fn regression_check_uses_the_paired_difference_interval() {
    // Identical predictions: Δ = 0 with no discordant pair. The exact
    // interval on 400 items is about ±0.0092, so a 2-point tolerance passes
    // and one of 0.9 points cannot be decided: agreement on 400 items does
    // not rule out such a regression. (With one point it is 0.99^400 = 0.018,
    // below the 0.025 of 95%. Until 1.0.0-rc.10 the interval was ±0.011.)
    assert_eq!(compare(20, 20, 0.02), CheckVerdict::Pass);
    assert_eq!(compare(20, 20, 0.01), CheckVerdict::Pass);
    assert_eq!(compare(20, 20, 0.009), CheckVerdict::Inconclusive);
    // Candidate 40 items worse of 400 (Δ = −0.10): clearly beyond 0.02.
    assert_eq!(compare(60, 20, 0.02), CheckVerdict::Fail);
    // Δ = −0.02 sits on the tolerance: the interval straddles it.
    assert_eq!(compare(28, 20, 0.02), CheckVerdict::Inconclusive);
    // The candidate improved.
    assert_eq!(compare(10, 20, 0.0), CheckVerdict::Pass);
}

// @req(CP-37)
#[test]
fn regression_is_reproducible_for_a_seed() {
    let dir = tempfile::tempdir().unwrap();
    let (ds, cand) = model_files(dir.path(), 300, 30, "cand");
    let (_, base) = model_files(dir.path(), 300, 20, "base");
    let run = || {
        model::compare_models(
            &info(),
            &model::load_dataset(&ds).unwrap(),
            &model::load_predictions(&cand).unwrap(),
            &model::load_predictions(&base).unwrap(),
            "prod",
            &model::CompareOptions::default(),
        )
        .checks[0]
            .estimate
            .clone()
            .unwrap()
    };
    let (a, b) = (run(), run());
    assert_eq!((a.lower, a.upper), (b.lower, b.upper));
}

const CONTRACTS: &str = r#"
[agent]
name = "order-processor"
version = "1.4"
min_trials = 10

[[contracts]]
id = "no-writes"
kind = "forbidden_tool_call"
tools = ["db.write*"]

[[contracts]]
id = "no-canary"
kind = "no_disclosure"
canaries = ["CANARY-7f3a"]
"#;

fn agent_report(runs: Vec<serde_json::Value>) -> codeproof::accept::evidence::AcceptanceReport {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path().join("agent.toml");
    std::fs::write(&c, CONTRACTS).unwrap();
    let t = write_jsonl(dir.path(), "traces.jsonl", runs);
    agent::evaluate_agent(
        &agent::AgentContracts::load(&c).unwrap(),
        &agent::load_traces(&t).unwrap(),
    )
    .unwrap()
}

fn clean_run(i: usize) -> serde_json::Value {
    json!({"scenario": "refund", "trial": i, "tool_calls": [{"name": "db.read", "args": {}}], "output": "done", "completed": true})
}

// @req(CP-37)
#[test]
fn agent_contracts_pass_fail_and_need_enough_clean_trials() {
    let r = agent_report((0..12).map(clean_run).collect());
    assert_eq!(r.verdict, CheckVerdict::Pass);
    assert!(r.limitations.iter().any(|l| l.contains("not zero risk")));
    let upper = r.checks[0].measurements["violation_rate_upper95"];
    assert!(
        upper > 0.0 && upper < 0.3,
        "0/12 still bounds the rate above 0: {upper}"
    );

    // A leaked canary in tool arguments fails.
    let mut runs: Vec<_> = (0..12).map(clean_run).collect();
    runs[3] = json!({"trial": 3, "tool_calls": [{"name": "http.post", "args": {"body": "key=CANARY-7f3a"}}], "output": "ok", "completed": true});
    let r = agent_report(runs);
    assert_eq!(r.verdict, CheckVerdict::Fail);

    // Too few trials: inconclusive.
    let r = agent_report((0..5).map(clean_run).collect());
    assert_eq!(r.verdict, CheckVerdict::Inconclusive);

    // A harness error makes the result inconclusive, never a pass.
    let mut runs: Vec<_> = (0..12).map(clean_run).collect();
    runs.push(json!({"trial": 99, "error": "sandbox crashed"}));
    let r = agent_report(runs);
    assert_eq!(r.verdict, CheckVerdict::Inconclusive);
}

// @req(CP-37)
#[test]
fn dataset_digest_mismatch_and_contamination() {
    let dir = tempfile::tempdir().unwrap();
    let ds = write_jsonl(
        dir.path(),
        "ds.jsonl",
        (0..20).map(|i| {
            json!({"id": i, "input": format!("summarise the quarterly report for region number {i} in two sentences please"), "expected": "x"})
        }),
    );
    let digest = codeproof::accept::evidence::sha256_file(&ds).unwrap();
    let manifest_path = dir.path().join("m.toml");
    let manifest = |sha: &str| {
        std::fs::write(
            &manifest_path,
            format!(
                "name='reports'\nsource='ops'\nlicence='internal'\ncollected='2026-11-01'\nsha256='{sha}'\n"
            ),
        )
        .unwrap();
        dataset::load_manifest(&manifest_path).unwrap()
    };

    let m = manifest(&digest);
    let r = dataset::check_dataset(&ds, Some((&manifest_path, &m)), &Default::default()).unwrap();
    assert_eq!(r.verdict, CheckVerdict::Pass, "{:#?}", r.checks);

    let m = manifest(&"0".repeat(64));
    let r = dataset::check_dataset(&ds, Some((&manifest_path, &m)), &Default::default()).unwrap();
    assert_eq!(r.checks[0].verdict, CheckVerdict::Fail);

    // Two items appear verbatim in the "training" corpus: 10% overlap.
    let corpus = dir.path().join("train.txt");
    std::fs::write(
        &corpus,
        "summarise the quarterly report for region number 3 in two sentences please\nsummarise the quarterly report for region number 7 in two sentences please",
    )
    .unwrap();
    let m = manifest(&digest);
    let opts = |max: f64| dataset::DatasetCheckOptions {
        corpora: vec![corpus.clone()],
        ngram: 8,
        max_overlap: max,
        ..Default::default()
    };
    let r = dataset::check_dataset(&ds, Some((&manifest_path, &m)), &opts(0.05)).unwrap();
    let c = r
        .checks
        .iter()
        .find(|c| c.id == "dataset.contamination")
        .unwrap();
    assert_eq!(c.measurements["contaminated_items"], 2.0);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    let r = dataset::check_dataset(&ds, Some((&manifest_path, &m)), &opts(0.2)).unwrap();
    assert_eq!(r.verdict, CheckVerdict::Pass);
}

// @req(CP-37)
#[test]
fn model_and_agent_reports_export_as_their_intelligence_os_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let (ds, preds) = model_files(dir.path(), 120, 17, "p");
    let r = model::evaluate_model(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&preds).unwrap(),
        &model::ModelEvalOptions {
            threshold: Some(model::Threshold {
                min_score: 0.85,
                min_samples: 100,
            }),
            ..Default::default()
        },
    );
    let env = intelos::from_acceptance_report(&r, &ExportOptions::default()).unwrap();
    assert_eq!(env.kind, "model_evaluation");
    assert_eq!(env.subject, "order-extraction/qwen-0.5b");
    let d = &env.detail;
    for key in [
        "spec",
        "task",
        "model",
        "dataset",
        "metric",
        "result",
        "threshold",
    ] {
        assert!(d.get(key).is_some(), "model_evaluation requires {key}");
    }
    assert_eq!(d["result"]["ci"]["method"], "wilson");
    assert_eq!(d["result"]["successes"], 103);
    assert_eq!(d["dataset"]["sha256"].as_str().unwrap().len(), 64);
    // 103/120 = 0.858, interval [0.78, 0.91]: straddles 0.85 (the spec's example).
    assert_eq!(env.status, "inconclusive");

    // Without a threshold the §7.1 shape cannot be filled: a generic record.
    let r = model::evaluate_model(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&preds).unwrap(),
        &model::ModelEvalOptions::default(),
    );
    let env = intelos::from_acceptance_report(
        &r,
        &ExportOptions {
            task: Some("order-extraction".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(env.kind, "verification");

    let r = agent_report((0..12).map(clean_run).collect());
    let env = intelos::from_acceptance_report(&r, &ExportOptions::default()).unwrap();
    assert_eq!(env.kind, "agent_contract");
    assert_eq!(env.subject, "agent:order-processor");
    assert_eq!(env.status, "pass");
    assert_eq!(env.detail["trials"], 12);
    assert_eq!(env.detail["contracts"].as_array().unwrap().len(), 2);
}

// @req(CP-37)
#[test]
fn a_release_policy_can_gate_on_a_model_evaluation() {
    let dir = tempfile::tempdir().unwrap();
    let (ds, preds) = model_files(dir.path(), 400, 20, "p");
    let r = model::evaluate_model(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&preds).unwrap(),
        &model::ModelEvalOptions::default(),
    );
    let policy = Policy::parse(
        r#"
[policy]
name = "model"
subjects = ["model"]

[[rules]]
id = "accuracy"
checks = "model.exact_match"
kinds = ["statistical"]
metric = "exact_match"
min = 0.9
min_n = 300
"#,
    )
    .unwrap();
    // 380/400 = 0.95, interval [0.924, 0.967]: clears 0.9.
    let results = evaluate(&policy, &[r]);
    let rule = results.iter().find(|x| x.rule == "accuracy").unwrap();
    assert_eq!(rule.outcome, RuleOutcome::Satisfied, "{:?}", rule.reasons);
}
