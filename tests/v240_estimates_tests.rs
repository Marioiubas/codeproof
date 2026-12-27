//! v0.24.0: statistics are estimates, never proof. Every statistical and
//! judgment path enforces a minimum n, non-degenerate intervals and
//! coverage, and the bench measures itself honestly. Each test pins one
//! roadmap item (G4, G5, G6, G9, O4, O5, O9) or a statistical property.

use codeproof::accept::eval::judge::{JudgeConfig, Label, calibrate};
use codeproof::accept::eval::model;
use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::import::formal::{self, FormalOptions, Tool};
use codeproof::accept::monitor::{MonitorOptions, monitor};
use codeproof::accept::policy::Policy;
use codeproof::accept::stats::{
    Rng, beta_quantile, clopper_pearson_interval, ln_gamma, paired_bootstrap_difference,
    paired_difference_exact_interval, regularized_incomplete_beta, sequential_confidence,
    wilson_interval, z_for_confidence,
};
use codeproof::bench::{BenchSuite, MIN_RULE_CASES, run_benchmark_suite};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_codeproof"))
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn write_jsonl(dir: &Path, name: &str, rows: impl Iterator<Item = serde_json::Value>) -> PathBuf {
    let p = dir.join(name);
    let mut f = std::fs::File::create(&p).unwrap();
    for r in rows {
        writeln!(f, "{r}").unwrap();
    }
    p
}

fn info() -> model::ModelInfo {
    model::ModelInfo {
        name: "m".into(),
        task: "t".into(),
        ..Default::default()
    }
}

fn est(value: f64, lower: f64, upper: f64, n: usize, method: &str) -> Estimate {
    Estimate {
        metric: "exact_match".into(),
        value,
        lower,
        upper,
        confidence: 0.95,
        n,
        trials: 1,
        method: method.into(),
        dataset_digest: None,
    }
}

fn est_report(e: Estimate) -> AcceptanceReport {
    let mut c = Check::new("model.exact_match", "acc", EvidenceKind::Statistical)
        .verdict(CheckVerdict::Info);
    c.estimate = Some(e);
    AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Model,
            name: "m".into(),
            version: None,
            digest: None,
        },
        vec![c],
    )
}

// ---------------------------------------------------------------------------
// Statistical properties (≥ 20)

// @req(CP-52)
#[test]
fn wilson_interval_has_positive_width_whenever_0_lt_k_lt_n() {
    for n in [2usize, 3, 5, 10, 30, 100, 1000] {
        for k in 1..n {
            let (lo, hi) = wilson_interval(k, n, 0.95);
            assert!(hi > lo, "k={k} n={n}");
            let p = k as f64 / n as f64;
            assert!(lo < p && p < hi, "k={k} n={n}");
        }
    }
}

// @req(CP-52)
#[test]
fn wilson_interval_is_never_degenerate_at_the_edges() {
    for n in [1usize, 2, 10, 1000] {
        let (lo, hi) = wilson_interval(0, n, 0.95);
        assert!(lo.abs() < 1e-12);
        assert!(hi > 0.0);
        let (lo, hi) = wilson_interval(n, n, 0.95);
        assert!(lo < 1.0);
        assert!((hi - 1.0).abs() < 1e-12);
    }
}

// @req(CP-52)
#[test]
fn clopper_pearson_has_positive_width_and_contains_the_estimate() {
    for n in [1usize, 2, 7, 30, 200] {
        for k in 0..=n {
            let (lo, hi) = clopper_pearson_interval(k, n, 0.95);
            assert!(hi > lo, "k={k} n={n}");
            let p = k as f64 / n as f64;
            assert!(lo <= p + 1e-12 && p <= hi + 1e-12, "k={k} n={n}");
        }
    }
}

// @req(CP-52)
#[test]
fn clopper_pearson_matches_known_values() {
    // k = 0: upper = 1 − (α/2)^(1/n).
    let (_, hi) = clopper_pearson_interval(0, 10, 0.95);
    assert!((hi - (1.0 - 0.025f64.powf(0.1))).abs() < 1e-9, "{hi}");
    // k = n: lower = (α/2)^(1/n).
    let (lo, _) = clopper_pearson_interval(10, 10, 0.95);
    assert!((lo - 0.025f64.powf(0.1)).abs() < 1e-9, "{lo}");
    // A textbook value: 5 of 20 at 95% is [0.0866, 0.4910].
    let (lo, hi) = clopper_pearson_interval(5, 20, 0.95);
    assert!((lo - 0.0866).abs() < 5e-4, "{lo}");
    assert!((hi - 0.4910).abs() < 5e-4, "{hi}");
}

// @req(CP-52)
#[test]
fn clopper_pearson_is_wider_than_wilson() {
    for (k, n) in [(1usize, 10usize), (5, 20), (50, 100), (99, 100)] {
        let (cl, ch) = clopper_pearson_interval(k, n, 0.95);
        let (wl, wh) = wilson_interval(k, n, 0.95);
        assert!(ch - cl >= wh - wl, "k={k} n={n}");
    }
}

// @req(CP-52)
#[test]
fn incomplete_beta_is_monotone_and_inverts() {
    for (a, b) in [(1.0, 1.0), (2.5, 7.0), (30.0, 4.0), (0.5, 0.5)] {
        let mut prev = 0.0;
        for i in 1..100 {
            let x = i as f64 / 100.0;
            let v = regularized_incomplete_beta(a, b, x);
            assert!(v >= prev - 1e-12, "a={a} b={b} x={x}");
            prev = v;
        }
        for p in [0.01, 0.25, 0.5, 0.9, 0.999] {
            let q = beta_quantile(p, a, b);
            assert!((regularized_incomplete_beta(a, b, q) - p).abs() < 1e-9);
        }
    }
    // I_x(1, 1) = x.
    assert!((regularized_incomplete_beta(1.0, 1.0, 0.3) - 0.3).abs() < 1e-12);
}

// @req(CP-52)
#[test]
fn ln_gamma_matches_factorials() {
    let mut f = 1.0f64;
    for n in 1..30 {
        f *= n as f64;
        assert!((ln_gamma(n as f64 + 1.0) - f.ln()).abs() < 1e-9, "n={n}");
    }
    assert!((ln_gamma(0.5) - std::f64::consts::PI.sqrt().ln()).abs() < 1e-12);
}

// @req(CP-52)
#[test]
fn exact_paired_interval_is_never_zero_width() {
    for n in [1usize, 10, 30, 400, 10_000] {
        let (d, lo, hi) = paired_difference_exact_interval(0, 0, n, 0.95);
        assert_eq!(d, 0.0);
        assert!(hi > lo, "n={n}");
        assert!(lo < 0.0 && hi > 0.0, "n={n}");
    }
}

// @req(CP-52)
#[test]
fn exact_paired_interval_contains_the_estimate_and_narrows_with_n() {
    let mut prev = f64::INFINITY;
    for n in [50usize, 100, 400, 1600] {
        let (b, c) = (n / 10, n / 20);
        let (d, lo, hi) = paired_difference_exact_interval(b, c, n, 0.95);
        assert!(lo < d && d < hi);
        assert!(hi - lo < prev);
        prev = hi - lo;
    }
}

// @req(CP-52)
#[test]
fn paired_bootstrap_without_discordance_is_zero_width() {
    // This is why the exact interval replaces it below `min_discordant`.
    let v = vec![1.0; 50];
    let (_, lo, hi) = paired_bootstrap_difference(&v, &v, 0.95, 500, 1);
    assert_eq!(lo, hi);
}

// @req(CP-52)
#[test]
fn confidence_is_never_silently_clamped() {
    assert!(z_for_confidence(1.0).is_nan());
    assert!(z_for_confidence(0.0).is_nan());
    assert!(z_for_confidence(1.5).is_nan());
    // 0.3 was once clamped to 0.5; now it is honoured.
    assert!((z_for_confidence(0.3) - 0.385_32).abs() < 1e-4);
    assert!((z_for_confidence(0.999_999_9) - 5.3267).abs() < 1e-3);
    let (lo, hi) = wilson_interval(5, 10, 1.0);
    let e = est(0.5, lo, hi, 10, "wilson");
    assert!(
        e.defects()
            .iter()
            .any(|d| d.contains("missing or malformed"))
    );
}

// @req(CP-52)
#[test]
fn zero_width_and_non_finite_estimates_are_defective() {
    assert!(
        est(1.0, 1.0, 1.0, 1, "bootstrap-percentile")
            .defects()
            .iter()
            .any(|d| d.contains("zero width"))
    );
    assert!(
        est(f64::NAN, 0.1, 0.9, 10, "wilson")
            .defects()
            .iter()
            .any(|d| d.contains("not a finite"))
    );
    assert!(est(0.5, 0.2, 0.8, 10, "wilson").defects().is_empty());
}

// @req(CP-52)
#[test]
fn sequential_confidence_spends_a_convergent_series() {
    let mut prev = 0.0;
    for k in 1..=10_000u32 {
        let c = sequential_confidence(0.95, k);
        assert!(c > prev && c < 1.0);
        prev = c;
    }
    let spent: f64 = (1..=10_000u32)
        .map(|k| 1.0 - sequential_confidence(0.95, k))
        .sum();
    assert!(spent < 0.05, "{spent}");
    assert!(sequential_confidence(0.95, 0).is_nan());
    assert!(
        (1.0 - sequential_confidence(0.95, 1) - 0.05 * 6.0 / std::f64::consts::PI.powi(2)).abs()
            < 1e-12
    );
}

fn wilson_coverage(p: f64, n: usize, sims: usize, seed: u64) -> f64 {
    let mut rng = Rng::new(seed);
    let threshold = (p * u64::MAX as f64) as u64;
    let mut hit = 0;
    for _ in 0..sims {
        let k = (0..n).filter(|_| rng.next_u64() < threshold).count();
        let (lo, hi) = wilson_interval(k, n, 0.95);
        if lo <= p && p <= hi {
            hit += 1;
        }
    }
    hit as f64 / sims as f64
}

// @req(CP-52)
#[test]
fn wilson_coverage_is_nominal_within_two_points() {
    for (p, n) in [(0.3, 100), (0.5, 60), (0.8, 200)] {
        let cov = wilson_coverage(p, n, 10_000, 7 + n as u64);
        assert!((cov - 0.95).abs() <= 0.02, "p={p} n={n} coverage={cov}");
    }
}

// @req(CP-52)
#[test]
fn paired_bootstrap_coverage_is_nominal_within_two_points() {
    // Pairs: the baseline is right with p=0.7; the candidate agrees with it
    // 80% of the time and is otherwise right with p=0.5. True Δ is
    // 0.2·(0.5) − 0.2·0.7 = −0.04.
    let true_delta = 0.2 * 0.5 - 0.2 * 0.7;
    let mut rng = Rng::new(42);
    let u = |rng: &mut Rng| rng.next_u64() as f64 / u64::MAX as f64;
    let sims = 10_000;
    let n = 120;
    let mut hit = 0;
    for s in 0..sims {
        let mut cand = Vec::with_capacity(n);
        let mut base = Vec::with_capacity(n);
        for _ in 0..n {
            let b = f64::from(u8::from(u(&mut rng) < 0.7));
            let c = if u(&mut rng) < 0.8 {
                b
            } else {
                f64::from(u8::from(u(&mut rng) < 0.5))
            };
            cand.push(c);
            base.push(b);
        }
        let (_, lo, hi) = paired_bootstrap_difference(&cand, &base, 0.95, 400, s as u64);
        if lo <= true_delta && true_delta <= hi {
            hit += 1;
        }
    }
    let cov = hit as f64 / sims as f64;
    assert!((cov - 0.95).abs() <= 0.02, "coverage={cov}");
}

// @req(CP-52)
#[test]
fn exact_paired_interval_covers_at_least_nominally() {
    // Few discordant pairs: the regime the exact interval exists for.
    let (pb, pc) = (0.01, 0.02);
    let true_delta = pc - pb;
    let mut rng = Rng::new(9);
    let u = |rng: &mut Rng| rng.next_u64() as f64 / u64::MAX as f64;
    let sims = 4000;
    let n = 300;
    let mut hit = 0;
    for _ in 0..sims {
        let (mut b, mut c) = (0, 0);
        for _ in 0..n {
            let x = u(&mut rng);
            if x < pb {
                b += 1;
            } else if x < pb + pc {
                c += 1;
            }
        }
        let (_, lo, hi) = paired_difference_exact_interval(b, c, n, 0.95);
        if lo <= true_delta && true_delta <= hi {
            hit += 1;
        }
    }
    let cov = hit as f64 / sims as f64;
    assert!(cov >= 0.95, "coverage={cov}");
}

// ---------------------------------------------------------------------------
// G5: eval compare

fn compare_files(
    dir: &Path,
    n: usize,
    cand_wrong: usize,
    base_wrong: usize,
    base_missing: usize,
) -> (PathBuf, PathBuf, PathBuf) {
    let ds = write_jsonl(
        dir,
        "ds.jsonl",
        (0..n).map(|i| json!({"id": i, "input": format!("q{i}"), "expected": format!("a{i}")})),
    );
    let pred = |wrong: usize, skip: usize, name: &str| {
        write_jsonl(
            dir,
            name,
            (skip..n).map(move |i| {
                json!({"id": i, "output": if i < wrong { "x".to_string() } else { format!("a{i}") }})
            }),
        )
    };
    (
        ds,
        pred(cand_wrong, 0, "cand.jsonl"),
        pred(base_wrong, base_missing, "base.jsonl"),
    )
}

fn compare(
    n: usize,
    cand_wrong: usize,
    base_wrong: usize,
    base_missing: usize,
    opts: model::CompareOptions,
) -> Check {
    let dir = tempfile::tempdir().unwrap();
    let (ds, cand, base) = compare_files(dir.path(), n, cand_wrong, base_wrong, base_missing);
    let r = model::compare_models(
        &info(),
        &model::load_dataset(&ds).unwrap(),
        &model::load_predictions(&cand).unwrap(),
        &model::load_predictions(&base).unwrap(),
        "prod",
        &model::CompareOptions {
            max_regression: Some(0.02),
            bootstrap_iterations: 1000,
            ..opts
        },
    );
    r.checks[0].clone()
}

// @req(CP-52)
#[test]
fn g5_compare_on_one_item_is_inconclusive() {
    // 0.22: n=1, identical → zero-width interval → PASS.
    let c = compare(1, 0, 0, 0, Default::default());
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert!(c.reasons.iter().any(|r| r.contains("below the minimum")));
    let e = c.estimate.unwrap();
    assert!(e.upper > e.lower, "the interval must not be zero-width");
    assert_eq!(e.method, "exact-paired-restricted-estimate");
}

// @req(CP-52)
#[test]
fn g5_missing_baseline_predictions_are_inconclusive_not_failures() {
    // 0.22: the baseline's missing items counted as baseline failures, so the
    // candidate looked better than it was.
    let c = compare(500, 0, 0, 40, Default::default());
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert_eq!(c.measurements["baseline_missing"], 40.0);
    assert!(
        c.reasons
            .iter()
            .any(|r| r.contains("baseline predictions do not cover 40"))
    );
}

// @req(CP-52)
#[test]
fn g5_min_samples_is_configurable() {
    let c = compare(
        20,
        0,
        0,
        0,
        model::CompareOptions {
            min_samples: 10,
            ..Default::default()
        },
    );
    // 20 identical items get past the sample-size gate, but the exact
    // interval at n=20 is far wider than ±0.02.
    assert_eq!(c.verdict, CheckVerdict::Inconclusive);
    assert!(!c.reasons.iter().any(|r| r.contains("below the minimum")));
    assert!(c.reasons.iter().any(|r| r.contains("discordant pair")));
}

// @req(CP-52)
#[test]
fn g5_many_discordant_pairs_keep_the_paired_bootstrap() {
    // Since 1.0.0-rc.11 the method is exact tests in place of the bootstrap.
    // Candidate wrong on items 0..100, baseline on 0..120: 20 discordant.
    let c = compare(1000, 100, 120, 0, Default::default());
    assert_eq!(
        c.estimate.unwrap().method,
        "exact-paired-restricted-estimate"
    );
}

// @req(CP-52)
#[test]
fn g5_cli_compare_reports_inconclusive_on_tiny_sets() {
    let dir = tempfile::tempdir().unwrap();
    let (ds, cand, base) = compare_files(dir.path(), 3, 0, 0, 0);
    let out = bin()
        .args([
            "--color", "never", "eval", "compare", "--model", "m", "--task", "t",
        ])
        .arg("--dataset")
        .arg(&ds)
        .arg("--predictions")
        .arg(&cand)
        .arg("--baseline")
        .arg(&base)
        .args(["--max-regression", "0.02"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["checks"][0]["verdict"], "inconclusive", "{stderr}");
    assert_ne!(out.status.code(), Some(0), "{stderr}");
}

// ---------------------------------------------------------------------------
// G4: judge calibration

fn labels(v: &[(&str, &str)], reviewer: Option<&str>) -> Vec<Label> {
    v.iter()
        .map(|(id, l)| Label {
            id: id.to_string(),
            label: l.to_string(),
            reviewer: reviewer.map(String::from),
        })
        .collect()
}

fn jcfg(min_n: Option<usize>) -> JudgeConfig {
    JudgeConfig {
        name: "j".into(),
        pass_label: "pass".into(),
        min_agreement: Some(0.6),
        min_calibration_n: min_n,
        ..Default::default()
    }
}

fn agreeing(n: usize, one_sided: bool) -> Vec<(String, String)> {
    (0..n)
        .map(|i| {
            let l = if one_sided || i % 2 == 0 {
                "pass"
            } else {
                "fail"
            };
            (format!("i{i}"), l.to_string())
        })
        .collect()
}

fn as_labels(v: &[(String, String)], r: Option<&str>) -> Vec<Label> {
    let refs: Vec<(&str, &str)> = v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    labels(&refs, r)
}

fn calibration(out: &codeproof::accept::eval::judge::JudgeOutcome) -> Check {
    out.report
        .checks
        .iter()
        .find(|c| c.id == "judge.j.calibration")
        .unwrap()
        .clone()
}

// @req(CP-52)
#[test]
fn g4_kappa_one_from_two_items_is_inconclusive() {
    let v = agreeing(2, false);
    let out = calibrate(
        "s",
        &jcfg(None),
        &as_labels(&v, None),
        "d",
        &as_labels(&v, Some("r")),
        "d",
    )
    .unwrap();
    let c = calibration(&out);
    assert_eq!(c.measurements["agreement_kappa"], 1.0);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert!(
        c.reasons
            .iter()
            .any(|r| r.contains("below the minimum of 30"))
    );
}

// @req(CP-52)
#[test]
fn g4_thirty_agreeing_items_with_both_labels_pass() {
    let v = agreeing(30, false);
    let out = calibrate(
        "s",
        &jcfg(None),
        &as_labels(&v, None),
        "d",
        &as_labels(&v, Some("r")),
        "d",
    )
    .unwrap();
    assert_eq!(calibration(&out).verdict, CheckVerdict::Pass);
    // The minimum is configurable both ways.
    let out = calibrate(
        "s",
        &jcfg(Some(40)),
        &as_labels(&v, None),
        "d",
        &as_labels(&v, Some("r")),
        "d",
    )
    .unwrap();
    assert_eq!(calibration(&out).verdict, CheckVerdict::Inconclusive);
}

// @req(CP-52)
#[test]
fn g4_one_sided_human_labels_are_inconclusive() {
    // Humans all said "pass"; the judge said "fail" once, so κ is defined
    // (and low), but the set never tested the judge on a human "fail".
    let h = agreeing(40, true);
    let mut j = h.clone();
    j[0].1 = "fail".into();
    let out = calibrate(
        "s",
        &JudgeConfig {
            min_agreement: Some(-1.0),
            ..jcfg(None)
        },
        &as_labels(&j, None),
        "d",
        &as_labels(&h, Some("r")),
        "d",
    )
    .unwrap();
    let c = calibration(&out);
    assert_eq!(c.measurements["human_label_classes"], 1.0);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert!(
        c.reasons
            .iter()
            .any(|r| r.contains("do not include both outcomes"))
    );
}

// @req(CP-52)
#[test]
fn g4_repeated_reviewer_labels_are_counted_once() {
    // One reviewer says "fail" three times, two others say "pass": the
    // majority is "pass", not "fail".
    let j = labels(&[("a", "pass")], None);
    let mut h = labels(&[("a", "fail"), ("a", "fail"), ("a", "fail")], Some("r1"));
    h.extend(labels(&[("a", "pass")], Some("r2")));
    h.extend(labels(&[("a", "pass")], Some("r3")));
    let out = calibrate("s", &jcfg(Some(1)), &j, "d", &h, "d").unwrap();
    let c = calibration(&out);
    assert_eq!(c.measurements["duplicate_reviewer_labels"], 2.0);
    assert!(!out.queue.iter().any(|q| q.reason.contains("disagrees")));
    // A reviewer contradicting themselves is an error in the file.
    let h = labels(&[("a", "fail"), ("a", "pass")], Some("r1"));
    assert!(calibrate("s", &jcfg(None), &j, "d", &h, "d").is_err());
}

// @req(CP-52)
#[test]
fn g4_pass_rate_is_an_estimate_with_an_interval() {
    let v = agreeing(30, false);
    let out = calibrate(
        "s",
        &jcfg(None),
        &as_labels(&v, None),
        "d",
        &as_labels(&v, Some("r")),
        "d",
    )
    .unwrap();
    let verdicts = out
        .report
        .checks
        .iter()
        .find(|c| c.id == "judge.j.verdicts")
        .unwrap();
    let e = verdicts.estimate.as_ref().unwrap();
    assert_eq!(e.metric, "pass_rate");
    assert_eq!(e.method, "wilson");
    assert_eq!(e.n, 30);
    assert!((e.value - 0.5).abs() < 1e-12);
    assert!(e.lower < 0.5 && e.upper > 0.5);
    assert!(e.defects().is_empty());
}

// ---------------------------------------------------------------------------
// G6: monitor

fn drift(b: Estimate, c: Estimate, opts: &MonitorOptions) -> Check {
    monitor(&est_report(b), &est_report(c), "b", "c", opts)
        .report
        .checks
        .into_iter()
        .find(|c| c.id == "monitor.drift.model.exact_match")
        .unwrap()
}

// @req(CP-52)
#[test]
fn g6_clustered_estimates_are_compared_for_real() {
    let base = est(0.9, 0.86, 0.94, 300, "clustered-bootstrap+wilson");
    let o = MonitorOptions::default();
    // 0.9 → 0.6: a real drop.
    let d = drift(
        base.clone(),
        est(0.6, 0.54, 0.66, 300, "clustered-bootstrap+wilson"),
        &o,
    );
    assert_eq!(d.verdict, CheckVerdict::Fail, "{:?}", d.reasons);
    // 0.9 → 0.91: no drop.
    let d = drift(
        base.clone(),
        est(0.91, 0.87, 0.95, 300, "clustered-bootstrap+wilson"),
        &o,
    );
    assert_eq!(d.verdict, CheckVerdict::Inconclusive, "{:?}", d.reasons);
    let d = drift(
        est(0.9, 0.899, 0.901, 300_000, "bootstrap-percentile"),
        est(0.91, 0.909, 0.911, 300_000, "bootstrap-percentile"),
        &o,
    );
    assert_eq!(d.verdict, CheckVerdict::Pass, "{:?}", d.reasons);
}

// @req(CP-52)
#[test]
fn g6_zero_width_estimates_are_inconclusive() {
    let d = drift(
        est(1.0, 1.0, 1.0, 1, "bootstrap-percentile"),
        est(1.0, 1.0, 1.0, 1, "bootstrap-percentile"),
        &MonitorOptions::default(),
    );
    assert_eq!(d.verdict, CheckVerdict::Inconclusive);
    assert!(d.reasons.iter().any(|r| r.contains("zero width")));
}

// @req(CP-52)
#[test]
fn g6_non_rate_estimates_stay_incomparable() {
    let mut b = est(120.0, 110.0, 130.0, 50, "bootstrap-percentile");
    b.metric = "exact_match".into();
    let c = est(400.0, 380.0, 420.0, 50, "bootstrap-percentile");
    let d = drift(b, c, &MonitorOptions::default());
    assert_eq!(d.verdict, CheckVerdict::Inconclusive);
    assert!(d.reasons.iter().any(|r| r.contains("not comparable")));
}

// @req(CP-52)
#[test]
fn g6_sequential_looks_widen_the_interval() {
    let b = est(0.9, 0.88, 0.92, 1000, "wilson");
    let c = est(0.88, 0.86, 0.90, 1000, "wilson");
    let one = drift(b.clone(), c.clone(), &MonitorOptions::default());
    let late = drift(
        b,
        c,
        &MonitorOptions {
            look: Some(50),
            ..Default::default()
        },
    );
    let (e1, e2) = (one.estimate.unwrap(), late.estimate.unwrap());
    assert!(e2.confidence > e1.confidence);
    assert!(e2.upper - e2.lower > e1.upper - e1.lower);
    assert_eq!(late.measurements["look"], 50.0);
}

// ---------------------------------------------------------------------------
// G9: formal vacuity

fn formal_import(tool: Tool, text: &str) -> Check {
    let dir = tempfile::tempdir().unwrap();
    let out = write(dir.path(), "out.txt", text);
    formal::import(
        &out,
        &FormalOptions {
            tool,
            subject: Some("svc".into()),
            name: Some("core".into()),
            specs: vec![],
        },
    )
    .unwrap()
    .checks
    .remove(0)
}

// @req(CP-52)
#[test]
fn g9_kani_unreachable_assertion_is_possibly_vacuous() {
    let text = "Checking harness h...\nCheck 1: h.assertion.1\n\t - Status: UNREACHABLE\n\t - Description: \"assertion failed: x > 0\"\n\nSUMMARY:\n ** 0 of 1 failed (1 unreachable)\n\nVERIFICATION:- SUCCESSFUL\n";
    let c = formal_import(Tool::Kani, text);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert!(c.reasons.iter().any(|r| r.contains("possibly vacuous")));
    assert_ne!(
        c.attributes.get("claim").map(String::as_str),
        Some("proven within scope")
    );
}

// @req(CP-52)
#[test]
fn g9_kani_unsatisfiable_cover_is_possibly_vacuous() {
    let text = "Checking harness h...\nCheck 2: h.cover.1\n\t - Status: UNSATISFIABLE\n\t - Description: \"cover condition: len > 3\"\n\nSUMMARY:\n ** 0 of 1 cover properties satisfied\n\nVERIFICATION:- SUCCESSFUL\n";
    let c = formal_import(Tool::Kani, text);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert_eq!(c.measurements["unsatisfiable_covers"], 1.0);
}

// @req(CP-52)
#[test]
fn g9_kani_reached_and_covered_is_still_proven() {
    let text = "Checking harness h...\nCheck 1: h.assertion.1\n\t - Status: SUCCESS\n\t - Description: \"assertion failed: x > 0\"\nCheck 2: h.cover.1\n\t - Status: SATISFIED\n\t - Description: \"cover condition: len > 3\"\n\nSUMMARY:\n ** 0 of 1 failed\n ** 1 of 1 cover properties satisfied\n\nVERIFICATION:- SUCCESSFUL\n";
    let c = formal_import(Tool::Kani, text);
    assert_eq!(c.verdict, CheckVerdict::Pass, "{:?}", c.reasons);
}

// @req(CP-52)
#[test]
fn g9_dafny_contradictory_assumptions_are_possibly_vacuous() {
    let text = "a.dfy(3,4): Warning: proved using contradictory assumptions: assertion\n\nDafny program verifier finished with 3 verified, 0 errors\n";
    let c = formal_import(Tool::Dafny, text);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    assert!(c.reasons.iter().any(|r| r.contains("possibly vacuous")));
}

// @req(CP-52)
#[test]
fn g9_tlc_trivial_state_space_is_possibly_vacuous() {
    let text = "TLC2 Version 2.18\nModel checking completed. No error has been found.\n1 states generated, 1 distinct states found, 0 states left on queue.\n";
    let c = formal_import(Tool::Tlc, text);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    let text = "TLC2 Version 2.18\nModel checking completed. No error has been found.\n40 states generated, 12 distinct states found, 0 states left on queue.\n";
    assert_eq!(formal_import(Tool::Tlc, text).verdict, CheckVerdict::Pass);
}

// ---------------------------------------------------------------------------
// O4 / O5: the bench measures itself honestly

// @req(CP-52)
#[test]
fn o4_empty_corpus_reports_null_and_exits_non_zero() {
    let dir = tempfile::tempdir().unwrap();
    let corpus = write(dir.path(), "c.json", "[]");
    let out = bin()
        .args([
            "--color", "never", "bench", "--suite", "heldout", "--format", "json", "--corpus",
        ])
        .arg(&corpus)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["precision"].is_null());
    assert!(v["recall"].is_null());
    assert!(v["f1"].is_null());
    assert!(v["precision_ci_95"].is_null());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a measurement"));
    let term = bin()
        .args([
            "--color", "never", "bench", "--suite", "heldout", "--corpus",
        ])
        .arg(&corpus)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&term.stdout);
    assert!(!text.contains("100.00%"), "{text}");
}

// @req(CP-52)
#[test]
fn o4_one_sided_heldout_corpus_exits_non_zero() {
    let dir = tempfile::tempdir().unwrap();
    let corpus = write(
        dir.path(),
        "c.json",
        r#"[{"id":"A","language":"rust","file_path":"src/a.rs","expected_defect":null,"source":"pub fn add(a: i32, b: i32) -> i32 { a + b }"}]"#,
    );
    let out = bin()
        .args([
            "--color", "never", "bench", "--suite", "heldout", "--format", "json", "--corpus",
        ])
        .arg(&corpus)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // No detections: precision is undefined, not 100%.
    assert!(v["precision"].is_null());
    assert!(String::from_utf8_lossy(&out.stderr).contains("one-sided"));
}

// @req(CP-52)
#[test]
fn o5_wrong_rule_detections_are_false_positives() {
    // Since 0.36 the built-in suites record the second defects their
    // cases have by definition as unscored, so this uses an external corpus
    // where a second rule fires on a defective case: `assert!(true)` is a
    // tautology (CP004, the label) and leaves the test with no
    // non-tautological assertion (CP003, unlabelled here).
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("c.json");
    std::fs::write(
        &corpus,
        r##"[
          {"id": "w1", "language": "rust", "file_path": "src/w1.rs", "expected_defect": "CP004",
           "source": "#[cfg(test)]\nmod t { #[test] fn bad() { assert!(true); } }\n"},
          {"id": "c1", "language": "rust", "file_path": "src/c1.rs", "expected_defect": null,
           "source": "pub fn add(a: i32, b: i32) -> i32 { a + b }\n"}
        ]"##,
    )
    .unwrap();
    let r = run_benchmark_suite(BenchSuite::Heldout, Some(&corpus)).unwrap();
    assert!(r.wrong_rule_detections > 0);
    assert_eq!(r.fp, r.wrong_rule_detections);
    let listed = r
        .misclassified
        .iter()
        .filter(|m| m.kind == "wrong_rule")
        .count();
    assert!(listed > 0);
    // The rule that fired carries the FP.
    let fps: usize = r.per_rule.iter().map(|x| x.fp).sum();
    assert_eq!(fps, r.fp);
    assert!(r.precision.unwrap() < 1.0);
    assert_eq!(r.recall, Some(1.0));
}

// @req(CP-52)
#[test]
fn o5_headline_is_suppressed_when_a_rule_is_thin() {
    let r = run_benchmark_suite(BenchSuite::Dev, None).unwrap();
    let thin = r
        .per_rule
        .iter()
        .any(|x| x.expected > 0 && x.expected < MIN_RULE_CASES);
    assert_eq!(r.headline_suppressed.is_some(), thin);
    let text = codeproof::bench::render_bench_terminal(&r);
    if thin {
        assert!(text.contains("not summarised"));
        assert!(!text.contains("Precision: "));
    }
    // A rule never expected and never fired has undefined, not perfect, ratios.
    if let Some(x) = r.per_rule.iter().find(|x| x.expected == 0 && x.fp == 0) {
        assert!(x.precision.is_none() && x.recall.is_none());
        assert!(x.recall_ci_95.is_none());
    }
}

// ---------------------------------------------------------------------------
// Policy and wording

// @req(CP-52)
#[test]
fn a_metric_rule_without_a_bound_is_a_validation_error() {
    let err = Policy::parse(
        "[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='model.*'\nmetric='accuracy'\n",
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("compares nothing"), "{err:#}");
    assert!(
        Policy::parse(
            "[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='model.*'\nmetric='accuracy'\nmin=0.9\n"
        )
        .is_ok()
    );
}

// @req(CP-52)
#[test]
fn proven_is_said_only_by_formal_checks() {
    // Lint: outside the formal importer, the claim word "proven" may appear
    // only negated ("unproven", "not proven") or in the legacy-alias note.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut bad = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("rs") {
                continue;
            }
            let rel = p
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel == "accept/import/formal.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            for (i, line) in text.lines().enumerate() {
                let lower = line.to_lowercase();
                let mut from = 0;
                while let Some(pos) = lower[from..].find("proven") {
                    let at = from + pos;
                    from = at + 6;
                    let before = &lower[..at];
                    let after = lower[at + 6..].chars().next();
                    let word_start = !before.ends_with(|c: char| c.is_alphanumeric());
                    let word_end = !after.is_some_and(|c| c.is_alphanumeric());
                    if !(word_start && word_end) {
                        continue; // "unproven", "provenance"
                    }
                    if before.trim_end().ends_with("not") {
                        continue;
                    }
                    // Lines that tie the word to formal evidence (the
                    // v1beta1 claim mapping and its validator).
                    if lower.contains("formal") {
                        continue;
                    }
                    // The legacy `proven` evidence-level alias in model.rs.
                    if rel == "model.rs" && (lower.contains("alias") || lower.contains("`proven`"))
                    {
                        continue;
                    }
                    bad.push(format!("src/{rel}:{}: {}", i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "\"proven\" outside formal checks:\n{}",
        bad.join("\n")
    );
}

// @req(CP-52)
#[test]
fn clopper_pearson_covers_at_least_nominally() {
    for (p, n) in [(0.05, 40usize), (0.5, 25), (0.93, 60)] {
        let mut rng = Rng::new(n as u64 * 31);
        let threshold = (p * u64::MAX as f64) as u64;
        let sims = 4000;
        let mut hit = 0;
        for _ in 0..sims {
            let k = (0..n).filter(|_| rng.next_u64() < threshold).count();
            let (lo, hi) = clopper_pearson_interval(k, n, 0.95);
            if lo <= p && p <= hi {
                hit += 1;
            }
        }
        let cov = hit as f64 / sims as f64;
        assert!(cov >= 0.94, "p={p} n={n} coverage={cov}");
    }
}

// @req(CP-52)
#[test]
fn intervals_narrow_as_n_grows() {
    let mut prev_w = f64::INFINITY;
    let mut prev_c = f64::INFINITY;
    for n in [10usize, 40, 160, 640, 2560] {
        let (wl, wh) = wilson_interval(n * 3 / 10, n, 0.95);
        let (cl, ch) = clopper_pearson_interval(n * 3 / 10, n, 0.95);
        assert!(wh - wl < prev_w && ch - cl < prev_c, "n={n}");
        prev_w = wh - wl;
        prev_c = ch - cl;
    }
}

// @req(CP-52)
#[test]
fn exact_paired_interval_is_antisymmetric() {
    for (b, c, n) in [(0usize, 3usize, 50usize), (4, 9, 200), (12, 1, 90)] {
        let (d1, l1, h1) = paired_difference_exact_interval(b, c, n, 0.95);
        let (d2, l2, h2) = paired_difference_exact_interval(c, b, n, 0.95);
        assert!((d1 + d2).abs() < 1e-12);
        assert!((l1 + h2).abs() < 1e-9 && (h1 + l2).abs() < 1e-9);
    }
}

// @req(CP-52)
#[test]
fn newcombe_difference_has_positive_width_for_interior_counts() {
    use codeproof::accept::monitor::newcombe_difference;
    for (s1, n1, s2, n2) in [
        (1usize, 10usize, 9usize, 10usize),
        (50, 100, 50, 100),
        (3, 7, 4, 9),
    ] {
        let (d, lo, hi) = newcombe_difference(s1, n1, s2, n2, 0.95);
        assert!(lo < d && d < hi);
    }
}

// @req(CP-52)
#[test]
fn bootstrap_intervals_are_reproducible_per_seed_and_reject_bad_confidence() {
    let c: Vec<f64> = (0..60).map(|i| f64::from(u8::from(i % 3 != 0))).collect();
    let b: Vec<f64> = (0..60).map(|i| f64::from(u8::from(i % 4 != 0))).collect();
    let a = paired_bootstrap_difference(&c, &b, 0.95, 500, 11);
    assert_eq!(a, paired_bootstrap_difference(&c, &b, 0.95, 500, 11));
    let (_, lo, hi) = paired_bootstrap_difference(&c, &b, 1.0, 500, 11);
    assert!(lo.is_nan() && hi.is_nan());
}

// ---------------------------------------------------------------------------
// Found by the pre-release debug pass

// @req(CP-52)
#[test]
fn debug_policy_refuses_kappa_from_a_tiny_calibration_without_min_agreement() {
    use codeproof::accept::policy::{RuleOutcome, evaluate};
    let j: Vec<(String, String)> = (0..100)
        .map(|i| {
            (
                format!("i{i}"),
                if i == 1 { "fail" } else { "pass" }.to_string(),
            )
        })
        .collect();
    let h = vec![
        ("i0".to_string(), "pass".to_string()),
        ("i1".to_string(), "fail".to_string()),
    ];
    let out = calibrate(
        "s",
        &JudgeConfig {
            min_agreement: None,
            ..jcfg(None)
        },
        &as_labels(&j, None),
        "d",
        &as_labels(&h, Some("r1")),
        "d",
    )
    .unwrap();
    let policy = Policy::parse(
        "[policy]\nname='p'\n[[rules]]\nid='q'\nchecks='judge.j.verdicts'\nkinds=['judgment']\nmin_agreement=0.6\nmetric='pass_rate'\nmin=0.5\n",
    )
    .unwrap();
    let res = evaluate(&policy, &[out.report]);
    let r = res.iter().find(|x| x.rule == "q").unwrap();
    assert_ne!(r.outcome, RuleOutcome::Satisfied, "{r:?}");
}

// @req(CP-52)
#[test]
fn debug_compare_with_errored_or_empty_predictions_is_inconclusive() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let n = 100;
    let ds = write_jsonl(
        d,
        "ds.jsonl",
        (0..n).map(|i| json!({"id": i, "input": "q", "expected": format!("a{i}")})),
    );
    let errored = write_jsonl(
        d,
        "err.jsonl",
        (0..n).map(|i| json!({"id": i, "error": "timeout"})),
    );
    let id_only = write_jsonl(d, "ids.jsonl", (0..n).map(|i| json!({"id": i})));
    let real = write_jsonl(
        d,
        "real.jsonl",
        (0..n).map(
            |i| json!({"id": i, "output": if i % 2 == 0 { format!("a{i}") } else { "x".into() }}),
        ),
    );
    for (cand, base) in [(&errored, &id_only), (&real, &errored), (&real, &id_only)] {
        let r = model::compare_models(
            &info(),
            &model::load_dataset(&ds).unwrap(),
            &model::load_predictions(cand).unwrap(),
            &model::load_predictions(base).unwrap(),
            "prod",
            &model::CompareOptions {
                max_regression: Some(0.05),
                bootstrap_iterations: 500,
                ..Default::default()
            },
        );
        let c = &r.checks[0];
        assert_eq!(
            c.verdict,
            CheckVerdict::Inconclusive,
            "{cand:?} vs {base:?}: {:?}",
            c.reasons
        );
        // An id-only line carries no prediction: it counts as missing.
        if base == &id_only {
            assert_eq!(c.measurements["baseline_missing"], n as f64);
        }
    }
}

// @req(CP-52)
#[test]
fn debug_monitor_does_not_pass_an_inconclusive_check() {
    let base = est_report(est(0.9, 0.88, 0.92, 2000, "wilson"));
    let mut cur = est_report(est(0.9, 0.88, 0.92, 2000, "wilson"));
    cur.checks[0].verdict = CheckVerdict::Inconclusive;
    cur.checks[0].reasons = vec!["the runner did not complete".into()];
    let r = monitor(&base, &cur, "b", "c", &MonitorOptions::default());
    let d = &r.report.checks[0];
    assert_eq!(d.verdict, CheckVerdict::Inconclusive);
    assert!(
        d.reasons
            .iter()
            .any(|x| x.contains("runner did not complete"))
    );
    assert_ne!(r.report.verdict, CheckVerdict::Pass);
}

// @req(CP-52)
#[test]
fn debug_kani_unreachable_cover_and_messaged_assertion_are_vacuous() {
    let cover = "Checking harness h...\nCheck 1: h.cover.1\n\t - Status: UNREACHABLE\n\t - Description: \"cover condition: len > 3\"\n\nSUMMARY:\n ** 0 of 1 cover properties satisfied (1 unreachable)\n\nVERIFICATION:- SUCCESSFUL\n";
    assert_eq!(
        formal_import(Tool::Kani, cover).verdict,
        CheckVerdict::Inconclusive
    );
    let msg = "Checking harness h...\nCheck 1: h.assertion.1\n\t - Status: UNREACHABLE\n\t - Description: \"balance never goes negative\"\n\nVERIFICATION:- SUCCESSFUL\n";
    assert_eq!(
        formal_import(Tool::Kani, msg).verdict,
        CheckVerdict::Inconclusive
    );
    // The summary alone, with its `(1 unreachable)` suffix, is enough.
    let summary_only = "Checking harness h...\nSUMMARY:\n ** 1 of 2 cover properties satisfied (1 unreachable)\n\nVERIFICATION:- SUCCESSFUL\n";
    let c = formal_import(Tool::Kani, summary_only);
    assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{:?}", c.reasons);
    let all_met = "Checking harness h...\nSUMMARY:\n ** 2 of 2 cover properties satisfied\n\nVERIFICATION:- SUCCESSFUL\n";
    assert_eq!(
        formal_import(Tool::Kani, all_met).verdict,
        CheckVerdict::Pass
    );
    // An unreachable overflow check in dead code is not a vacuous proof.
    let arith = "Checking harness h...\nCheck 1: h.arithmetic_overflow.1\n\t - Status: UNREACHABLE\n\t - Description: \"attempt to add with overflow\"\nCheck 2: h.assertion.1\n\t - Status: SUCCESS\n\t - Description: \"x > 0\"\n\nVERIFICATION:- SUCCESSFUL\n";
    assert_eq!(formal_import(Tool::Kani, arith).verdict, CheckVerdict::Pass);
}

// @req(CP-52)
#[test]
fn debug_judge_both_outcomes_means_pass_and_not_pass_after_normalising() {
    // "unclear" and "Pass" are not a second outcome.
    for odd in ["unclear", "Pass", " pass "] {
        let mut h = agreeing(40, true);
        h[0].1 = odd.into();
        let out = calibrate(
            "s",
            &jcfg(None),
            &as_labels(&h, None),
            "d",
            &as_labels(&h, Some("r")),
            "d",
        )
        .unwrap();
        assert_ne!(calibration(&out).verdict, CheckVerdict::Pass, "{odd}");
    }
}

// @req(CP-52)
#[test]
fn debug_reviewer_names_and_anonymous_repeats_are_deduplicated() {
    let j = labels(&[("a", "pass")], None);
    let mut h = labels(&[("a", "fail")], Some("bob"));
    h.extend(labels(&[("a", "pass")], Some("alice")));
    h.extend(labels(&[("a", "pass")], Some("Alice ")));
    let out = calibrate("s", &jcfg(Some(1)), &j, "d", &h, "d").unwrap();
    // Without the duplicate the item is a 1–1 tie: reviewers disagree.
    assert!(out.queue.iter().any(|q| q.reason == "reviewers disagree"));
    let mut h = labels(&[("a", "fail")], Some("bob"));
    h.extend(labels(&[("a", "pass"), ("a", "pass")], None));
    let out = calibrate("s", &jcfg(Some(1)), &j, "d", &h, "d").unwrap();
    assert!(out.queue.iter().any(|q| q.reason == "reviewers disagree"));
}

// @req(CP-52)
#[test]
fn debug_invalid_confidence_is_refused_not_rounded() {
    use codeproof::accept::stats::required_sample_size;
    assert_eq!(required_sample_size(0.5, 0.01, 1.0), usize::MAX);
    assert_eq!(required_sample_size(0.5, 0.01, f64::NAN), usize::MAX);
    for c in ["1.0", "0", "1.5", "NaN"] {
        let out = bin()
            .args([
                "eval",
                "sample-size",
                "--p",
                "0.5",
                "--margin",
                "0.01",
                "--confidence",
                c,
            ])
            .output()
            .unwrap();
        assert_ne!(out.status.code(), Some(0), "{c}");
    }
}

// @req(CP-52)
#[test]
fn debug_non_finite_policy_bounds_are_errors() {
    for b in ["min = nan", "max = nan", "min = -inf", "max = inf"] {
        let t =
            format!("[policy]\nname='p'\n[[rules]]\nid='a'\nchecks='model.*'\nmetric='m'\n{b}\n");
        assert!(Policy::parse(&t).is_err(), "{b}");
    }
}

// @req(CP-52)
#[test]
fn debug_tlc_thousands_separators_are_read() {
    let text = "TLC2 Version 2.18\nModel checking completed. No error has been found.\n4,219 states generated, 1,000 distinct states found, 0 states left on queue.\n";
    let c = formal_import(Tool::Tlc, text);
    assert_eq!(c.verdict, CheckVerdict::Pass, "{:?}", c.reasons);
    assert_eq!(c.measurements["distinct_states"], 1000.0);
    assert_eq!(c.measurements["states_generated"], 4219.0);
    let text = "TLC2 Version 2.18\nModel checking completed. No error has been found.\n9,000 states generated, 2,345 distinct states found, 1,200 states left on queue.\n";
    assert_eq!(
        formal_import(Tool::Tlc, text).verdict,
        CheckVerdict::Inconclusive
    );
}

// @req(CP-52)
#[test]
fn g4_too_small_calibration_routes_unlabelled_items_to_humans() {
    let h = agreeing(10, false);
    let mut j = h.clone();
    j.push(("extra".into(), "pass".into()));
    let out = calibrate(
        "s",
        &jcfg(None),
        &as_labels(&j, None),
        "d",
        &as_labels(&h, Some("r")),
        "d",
    )
    .unwrap();
    assert!(
        out.queue
            .iter()
            .any(|q| q.id == "extra" && q.human_labels.is_empty()),
        "{:?}",
        out.queue
    );
    let verdicts = out
        .report
        .checks
        .iter()
        .find(|c| c.id == "judge.j.verdicts")
        .unwrap();
    assert_eq!(verdicts.verdict, CheckVerdict::Inconclusive);
    assert!(!verdicts.measurements.contains_key("agreement_kappa"));
}

// @req(CP-52)
#[test]
fn exact_paired_interval_spends_alpha_over_four_per_bound() {
    // b = c = 0: the upper bound is the one-sided Clopper–Pearson bound on
    // c at α/4, i.e. 1 − (α/4)^(1/n).
    let (_, lo, hi) = paired_difference_exact_interval(0, 0, 400, 0.95);
    let expect = 1.0 - (0.05f64 / 4.0).powf(1.0 / 400.0);
    assert!((hi - expect).abs() < 1e-9, "{hi} vs {expect}");
    assert!((lo + expect).abs() < 1e-9);
}
