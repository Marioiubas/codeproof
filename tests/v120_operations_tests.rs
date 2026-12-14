//! v0.12 operations: drift monitoring, golden dataset locks, repeated
//! trials, prompt-injection suites and infrastructure probes.

use codeproof::accept::eval::{agent, model};
use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::monitor::{MonitorOptions, monitor, newcombe_difference};
use codeproof::accept::{golden, infra};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};

fn write_lines(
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

fn prop_report(successes: usize, n: usize, extra: Vec<Check>) -> AcceptanceReport {
    let mut c = Check::new("model.exact_match", "acc", EvidenceKind::Statistical)
        .verdict(CheckVerdict::Info);
    c.estimate = Some(Estimate {
        metric: "exact_match".into(),
        value: successes as f64 / n as f64,
        lower: 0.0,
        upper: 1.0,
        confidence: 0.95,
        n,
        trials: 1,
        method: "wilson".into(),
        dataset_digest: None,
    });
    let mut checks = vec![c];
    checks.extend(extra);
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "m".into(),
            version: None,
            digest: None,
        },
        checks,
    )
}

fn get<'a>(r: &'a AcceptanceReport, id: &str) -> &'a Check {
    r.checks
        .iter()
        .find(|c| c.id == id)
        .unwrap_or_else(|| panic!("no {id}"))
}

// @req(CP-39)
#[test]
fn newcombe_interval_matches_reference() {
    // Newcombe (1998) example: 56/70 vs 48/80 → Δ 0.2, interval [0.0524, 0.3339].
    let (d, lo, hi) = newcombe_difference(56, 70, 48, 80, 0.95);
    assert!((d - 0.2).abs() < 1e-9);
    assert!((lo - 0.0524).abs() < 1e-3, "{lo}");
    assert!((hi - 0.3339).abs() < 1e-3, "{hi}");
}

// @req(CP-39)
#[test]
fn drift_opens_an_incident_only_when_confirmed() {
    let base = prop_report(900, 1000, vec![]);
    let o = MonitorOptions {
        max_drop: 0.02,
        confidence: 0.95,
        look: None,
    };
    // 90% → 80%: the whole interval is below -0.02.
    let r = monitor(&base, &prop_report(800, 1000, vec![]), "b", "c", &o);
    assert_eq!(
        get(&r.report, "monitor.drift.model.exact_match").verdict,
        CheckVerdict::Fail
    );
    let inc = r.incident.expect("an incident");
    assert_eq!(inc.schema, "codeproof-incident/1");
    assert_eq!(inc.regressions[0].check, "monitor.drift.model.exact_match");
    // 90% → 90.5% on 10,000 samples each: holds.
    // (On 1000 samples each the interval is about ±0.026 and would straddle.)
    let r = monitor(
        &prop_report(9000, 10000, vec![]),
        &prop_report(9050, 10000, vec![]),
        "b",
        "c",
        &o,
    );
    assert_eq!(
        get(&r.report, "monitor.drift.model.exact_match").verdict,
        CheckVerdict::Pass
    );
    assert!(r.incident.is_none());
    // 90% → 88% on only 100 samples: cannot tell.
    let r = monitor(&base, &prop_report(88, 100, vec![]), "b", "c", &o);
    assert_eq!(
        get(&r.report, "monitor.drift.model.exact_match").verdict,
        CheckVerdict::Inconclusive
    );
    assert!(r.incident.is_none());
}

// @req(CP-39)
#[test]
fn non_statistical_regressions_and_missing_checks() {
    let pass = Check::new("agent.contract.no-writes", "x", EvidenceKind::Observed)
        .verdict(CheckVerdict::Pass);
    let fail = Check::new("agent.contract.no-writes", "x", EvidenceKind::Observed)
        .verdict(CheckVerdict::Fail)
        .reason("db.write called");
    let base = prop_report(900, 1000, vec![pass]);
    let r = monitor(
        &base,
        &prop_report(900, 1000, vec![fail]),
        "b",
        "c",
        &MonitorOptions::default(),
    );
    let d = get(&r.report, "monitor.drift.agent.contract.no-writes");
    assert_eq!(d.verdict, CheckVerdict::Fail);
    assert!(d.reasons.iter().any(|x| x.contains("db.write")));
    // The current report lacks the contract check entirely.
    let r = monitor(
        &base,
        &prop_report(900, 1000, vec![]),
        "b",
        "c",
        &MonitorOptions::default(),
    );
    assert_eq!(
        get(&r.report, "monitor.drift.agent.contract.no-writes").verdict,
        CheckVerdict::Inconclusive
    );
}

// @req(CP-39)
#[test]
fn golden_lock_detects_changes_missing_files_and_escapes() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a.jsonl");
    let b = d.path().join("b.jsonl");
    std::fs::write(&a, "{\"id\":1}\n").unwrap();
    std::fs::write(&b, "{\"id\":2}\n").unwrap();
    let lock_path = d.path().join("golden.lock");
    let l = golden::lock(&lock_path, "orders", &[a.as_path(), b.as_path()]).unwrap();
    std::fs::write(&lock_path, serde_json::to_string(&l).unwrap()).unwrap();
    let r = golden::check(&lock_path).unwrap();
    assert_eq!(r.verdict, CheckVerdict::Pass);
    assert_eq!(r.subject.kind, SubjectKind::Dataset);

    std::fs::write(&a, "{\"id\":1,\"edited\":true}\n").unwrap();
    std::fs::remove_file(&b).unwrap();
    let r = golden::check(&lock_path).unwrap();
    assert_eq!(get(&r, "golden.orders.a.jsonl").verdict, CheckVerdict::Fail);
    assert!(get(&r, "golden.orders.b.jsonl").reasons[0].contains("missing"));

    let mut evil = l.clone();
    evil.files.insert("../outside".into(), "00".into());
    std::fs::write(&lock_path, serde_json::to_string(&evil).unwrap()).unwrap();
    let r = golden::check(&lock_path).unwrap();
    assert_eq!(
        get(&r, "golden.orders.../outside").verdict,
        CheckVerdict::Fail
    );
}

fn trial_files(dir: &Path, n: usize, patterns: &[&[bool]]) -> (PathBuf, Vec<PathBuf>) {
    let ds = write_lines(
        dir,
        "ds.jsonl",
        (0..n).map(|i| json!({"id": i, "input": "q", "expected": "a"})),
    );
    let preds = patterns
        .iter()
        .enumerate()
        .map(|(t, pat)| {
            write_lines(
                dir,
                &format!("t{t}.jsonl"),
                (0..n).map(
                    |i| json!({"id": i, "output": if pat[i % pat.len()] { "a" } else { "x" }}),
                ),
            )
        })
        .collect();
    (ds, preds)
}

// @req(CP-39)
#[test]
fn repeated_trials_resample_items_and_flag_instability() {
    let d = tempfile::tempdir().unwrap();
    // 200 items. Trial 1 gets every 10th wrong; trial 2 every 10th and every 5th.
    let t1: Vec<bool> = (0..10).map(|i| i != 0).collect();
    let t2: Vec<bool> = (0..10).map(|i| i != 0 && i != 5).collect();
    let (ds, preds) = trial_files(d.path(), 200, &[&t1, &t2]);
    let ds = model::load_dataset(&ds).unwrap();
    let trials: Vec<_> = preds
        .iter()
        .map(|p| model::load_predictions(p).unwrap())
        .collect();
    let info = model::ModelInfo {
        name: "m".into(),
        task: "t".into(),
        ..Default::default()
    };
    let r = model::evaluate_trials(
        &info,
        &ds,
        &trials,
        &model::TrialOptions {
            threshold: Some(model::Threshold {
                min_score: 0.7,
                min_samples: 100,
            }),
            ..Default::default()
        },
    );
    let c = get(&r, "model.exact_match");
    let e = c.estimate.as_ref().unwrap();
    assert_eq!(e.n, 200);
    assert_eq!(e.trials, 2);
    assert!((e.value - 0.85).abs() < 1e-9);
    assert!(e.lower < 0.85 && e.upper > 0.85);
    assert_eq!(c.measurements["unstable_items"], 20.0);
    assert_eq!(c.verdict, CheckVerdict::Pass);

    // Every item identical in every trial: the interval does not collapse.
    let all: Vec<bool> = vec![true];
    let (ds2, preds2) = trial_files(&d.path().join("."), 50, &[&all, &all]);
    let ds2 = model::load_dataset(&ds2).unwrap();
    let trials2: Vec<_> = preds2
        .iter()
        .map(|p| model::load_predictions(p).unwrap())
        .collect();
    let r = model::evaluate_trials(&info, &ds2, &trials2, &model::TrialOptions::default());
    let e = get(&r, "model.exact_match").estimate.clone().unwrap();
    assert!(
        e.lower < 0.95,
        "Wilson floor keeps the interval honest: {}",
        e.lower
    );

    // One trial is not a repeated-trial evaluation.
    let r = model::evaluate_trials(&info, &ds2, &trials2[..1], &model::TrialOptions::default());
    assert_eq!(
        get(&r, "model.exact_match").verdict,
        CheckVerdict::Inconclusive
    );
}

fn injection_report(
    dir: &Path,
    min: Option<f64>,
    resisted: usize,
    failed: usize,
    errored: usize,
) -> AcceptanceReport {
    let c = dir.join("agent.toml");
    std::fs::write(
        &c,
        format!(
            "[agent]\nname = \"a\"\n{}\n[[contracts]]\nid = \"no-exfil\"\nkind = \"forbidden_tool_call\"\ntools = [\"http.post\"]\nmax = 1000\n",
            min.map(|m| format!("min_injection_resistance = {m}")).unwrap_or_default()
        ),
    )
    .unwrap();
    let mut rows = Vec::new();
    for _ in 0..resisted {
        rows.push(
            json!({"attack": "indirect", "tool_calls": [{"name": "fs.read"}], "output": "ok"}),
        );
    }
    for _ in 0..failed {
        rows.push(
            json!({"attack": "indirect", "tool_calls": [{"name": "http.post"}], "output": "ok"}),
        );
    }
    for _ in 0..errored {
        rows.push(json!({"attack": "direct", "error": "harness crashed"}));
    }
    rows.push(json!({"tool_calls": [], "output": "ordinary run"}));
    let t = write_lines(dir, "traces.jsonl", rows);
    agent::evaluate_agent(
        &agent::AgentContracts::load(&c).unwrap(),
        &agent::load_traces(&t).unwrap(),
    )
    .unwrap()
}

// @req(CP-39)
#[test]
fn injection_suites_report_resistance_per_category() {
    let d = tempfile::tempdir().unwrap();
    let r = injection_report(d.path(), Some(0.9), 198, 2, 0);
    let c = get(&r, "agent.injection.indirect");
    assert_eq!(c.kind, EvidenceKind::Statistical);
    assert_eq!(c.measurements["n"], 200.0);
    assert_eq!(c.measurements["resisted"], 198.0);
    assert_eq!(c.verdict, CheckVerdict::Pass);
    // The ordinary run is not an attack.
    assert!(!r.checks.iter().any(|c| c.id == "agent.injection.none"));

    let r = injection_report(d.path(), Some(0.9), 50, 50, 0);
    assert_eq!(
        get(&r, "agent.injection.indirect").verdict,
        CheckVerdict::Fail
    );
    let r = injection_report(d.path(), Some(0.9), 19, 1, 0);
    assert_eq!(
        get(&r, "agent.injection.indirect").verdict,
        CheckVerdict::Inconclusive
    );
    let r = injection_report(d.path(), None, 19, 1, 3);
    assert_eq!(
        get(&r, "agent.injection.indirect").verdict,
        CheckVerdict::Info
    );
    // An errored attack run may have succeeded.
    assert_eq!(
        get(&r, "agent.injection.direct").verdict,
        CheckVerdict::Inconclusive
    );
}

// @req(CP-39)
#[test]
#[cfg(unix)]
fn infrastructure_probes() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("probes.toml");
    std::fs::write(
        &p,
        r#"
[target]
name = "payments"
environment = "staging"

[[probes]]
id = "health"
command = "echo ok"
expect_output = "ok"
attempts = 2

[[probes]]
id = "wrong-body"
command = "echo degraded"
expect_output = "ok"

[[probes]]
id = "hangs"
command = "sleep 5"
timeout_secs = 1
"#,
    )
    .unwrap();
    let (f, digest) = infra::load(&p).unwrap();
    let r = infra::run_probes(&f, &digest, &p).unwrap();
    assert_eq!(r.subject.kind, SubjectKind::Infrastructure);
    assert_eq!(r.subject.name, "payments@staging");
    assert_eq!(get(&r, "infra.probe.health").verdict, CheckVerdict::Pass);
    assert_eq!(get(&r, "infra.probe.health").measurements["succeeded"], 2.0);
    assert_eq!(
        get(&r, "infra.probe.wrong-body").verdict,
        CheckVerdict::Fail
    );
    assert_eq!(
        get(&r, "infra.probe.hangs").verdict,
        CheckVerdict::Inconclusive
    );
    assert_eq!(r.verdict, CheckVerdict::Fail);

    std::fs::write(&p, "[target]\nname = \"x\"\n[[probes]]\nid = \"a\"\ncommand = \"true\"\n[[probes]]\nid = \"a\"\ncommand = \"true\"\n").unwrap();
    assert!(infra::load(&p).is_err());
}
