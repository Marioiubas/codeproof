//! v0.31.0: IntelligenceOS acceptance at scale (CP-59).
//!
//! Multiplicity control across the statistical checks of one decision,
//! sequential monitoring, sliced evaluation, agent contracts v2,
//! infrastructure drift and policy-engine import, evaluation attestations
//! and the v1beta1 envelope. Statistical evidence stays separate from
//! proof throughout.

use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::monitor::{MonitorOptions, monitor};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use codeproof::accept::stats::{Rng, wilson_interval};

/// Binomial draws by inverse CDF: one random number per draw.
struct Binomial {
    cdf: Vec<f64>,
}

impl Binomial {
    fn new(n: usize, p: f64) -> Self {
        let mut pmf = vec![0.0; n + 1];
        // log-space pmf so n in the hundreds does not underflow.
        let lp = p.ln();
        let lq = (1.0 - p).ln();
        let mut ln_c = 0.0;
        for (k, slot) in pmf.iter_mut().enumerate() {
            if k > 0 {
                ln_c += ((n - k + 1) as f64).ln() - (k as f64).ln();
            }
            *slot = (ln_c + k as f64 * lp + (n - k) as f64 * lq).exp();
        }
        let mut acc = 0.0;
        let cdf = pmf
            .iter()
            .map(|v| {
                acc += v;
                acc
            })
            .collect();
        Self { cdf }
    }

    fn draw(&self, rng: &mut Rng) -> usize {
        let u = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        self.cdf.partition_point(|&c| c < u).min(self.cdf.len() - 1)
    }
}

fn wilson_check(id: &str, successes: usize, n: usize) -> Check {
    let (lo, hi) = wilson_interval(successes, n, 0.95);
    let mut c = Check::new(id, id, EvidenceKind::Statistical).verdict(CheckVerdict::Pass);
    c.estimate = Some(Estimate {
        metric: "accuracy".into(),
        value: successes as f64 / n as f64,
        lower: lo,
        upper: hi,
        confidence: 0.95,
        n,
        trials: 1,
        method: "wilson".into(),
        dataset_digest: None,
    });
    c
}

fn model_subject() -> Subject {
    Subject {
        kind: SubjectKind::Model,
        name: "m".into(),
        version: None,
        digest: None,
    }
}

fn policy_with(checks: usize, multiplicity: &str, min: f64) -> Policy {
    let mut text = format!(
        "[policy]\nname = \"fleet\"\nmultiplicity = \"{multiplicity}\"\n{}",
        if multiplicity == "none" {
            String::new()
        } else {
            "family_alpha = 0.05\n".into()
        }
    );
    for i in 0..checks {
        text.push_str(&format!(
            "\n[[rules]]\nid = \"r{i}\"\nchecks = \"model.c{i}\"\nmetric = \"accuracy\"\nmin = {min}\n"
        ));
    }
    Policy::parse(&text).unwrap()
}

/// Share of decisions in which at least one rule is satisfied, when every
/// one of `checks` models is exactly at the threshold (the null holds).
fn any_false_accept(policy: &Policy, checks: usize, runs: usize, n: usize, rate: f64) -> f64 {
    let bin = Binomial::new(n, rate);
    let mut rng = Rng::new(0x5eed_0031);
    let mut hits = 0;
    for _ in 0..runs {
        let cs = (0..checks)
            .map(|i| wilson_check(&format!("model.c{i}"), bin.draw(&mut rng), n))
            .collect();
        let report = AcceptanceReport::new(model_subject(), cs);
        if evaluate(policy, &[report])
            .iter()
            .any(|r| r.outcome == RuleOutcome::Satisfied)
        {
            hits += 1;
        }
    }
    hits as f64 / runs as f64
}

// @req(CP-59)
#[test]
fn holm_keeps_the_family_wise_false_accept_rate_at_five_percent() {
    const CHECKS: usize = 50;
    const RUNS: usize = 10_000;
    // Every model is exactly at the 0.9 threshold: any accept is false.
    let holm = any_false_accept(&policy_with(CHECKS, "holm", 0.9), CHECKS, RUNS, 200, 0.9);
    assert!(holm <= 0.05, "Holm family-wise false-accept rate {holm}");
    let by = any_false_accept(&policy_with(CHECKS, "by", 0.9), CHECKS, RUNS, 200, 0.9);
    assert!(by <= 0.05, "BY false-accept rate under the full null {by}");
    // Positive control: without a correction, 50 looks at 95% intervals
    // let a null check through in most decisions.
    let none = any_false_accept(&policy_with(CHECKS, "none", 0.9), CHECKS, 2_000, 200, 0.9);
    assert!(none > 0.3, "uncorrected false-accept rate {none}");
}

// @req(CP-59)
#[test]
fn holm_still_accepts_models_that_clear_the_bar() {
    // Power: 50 models at 0.97 against a 0.9 threshold, n = 400.
    let policy = policy_with(50, "holm", 0.9);
    let bin = Binomial::new(400, 0.97);
    let mut rng = Rng::new(7);
    let mut all = 0;
    for _ in 0..200 {
        let cs = (0..50)
            .map(|i| wilson_check(&format!("model.c{i}"), bin.draw(&mut rng), 400))
            .collect();
        let results = evaluate(&policy, &[AcceptanceReport::new(model_subject(), cs)]);
        if results.iter().all(|r| r.outcome == RuleOutcome::Satisfied) {
            all += 1;
        }
    }
    assert!(
        all >= 180,
        "only {all}/200 decisions accepted every good model"
    );
}

// @req(CP-59)
#[test]
fn the_adjusted_level_is_recorded_per_check() {
    let policy = policy_with(5, "holm", 0.8);
    let report = AcceptanceReport::new(
        model_subject(),
        vec![
            wilson_check("model.c0", 190, 200), // clears 0.8 easily
            wilson_check("model.c1", 172, 200), // exact p = 0.0179
            wilson_check("model.c2", 130, 200), // below the bar
            wilson_check("model.c3", 130, 200),
            wilson_check("model.c4", 130, 200),
        ],
    );
    let results = evaluate(&policy, &[report]);
    let adj: Vec<_> = results.iter().flat_map(|r| r.adjustments.clone()).collect();
    assert_eq!(adj.len(), 5);
    for a in &adj {
        assert_eq!(a.procedure, "holm");
        assert_eq!(a.p_method, "exact-binomial");
        assert_eq!(a.family_size, 5);
        assert_eq!(a.bound, ">= 0.8");
    }
    let by_check = |c: &str| adj.iter().find(|a| a.check == c).unwrap();
    // Smallest p is tested at α/5, the next at α/4.
    assert!((by_check("model.c0").adjusted_alpha - 0.01).abs() < 1e-12);
    assert!(by_check("model.c0").rejected);
    let c1 = by_check("model.c1");
    assert!((c1.adjusted_alpha - 0.0125).abs() < 1e-12, "{c1:?}");
    assert!((c1.p_value - 0.017_929).abs() < 1e-5, "{c1:?}");
    assert!(!c1.rejected);
    // Holm stops at the first non-rejection.
    assert!(!by_check("model.c2").rejected);
    assert_eq!(results[0].outcome, RuleOutcome::Satisfied);
    // The 95% interval of c1 clears 0.8 on its own, so without the
    // correction it would pass; with it, it is unresolved, never violated.
    let (lo, _) = wilson_interval(172, 200, 0.95);
    assert!(lo > 0.8, "{lo}");
    assert_eq!(results[1].outcome, RuleOutcome::Unresolved, "{results:?}");
    assert!(
        results[1].reasons[0].contains("holm-adjusted"),
        "{results:?}"
    );
    // A check below the bar is still a violation: correction never rescues.
    assert_eq!(results[2].outcome, RuleOutcome::Violated);

    // The same five checks without a correction: c1 passes.
    let plain = policy_with(5, "none", 0.8);
    let report = AcceptanceReport::new(
        model_subject(),
        vec![
            wilson_check("model.c0", 190, 200),
            wilson_check("model.c1", 172, 200),
            wilson_check("model.c2", 130, 200),
            wilson_check("model.c3", 130, 200),
            wilson_check("model.c4", 130, 200),
        ],
    );
    let results = evaluate(&plain, &[report]);
    assert_eq!(results[1].outcome, RuleOutcome::Satisfied);
    assert!(results.iter().all(|r| r.adjustments.is_empty()));
}

// @req(CP-59)
#[test]
fn intervals_that_cannot_be_inverted_are_corrected_conservatively() {
    // A clustered-bootstrap interval has no exact p-value: a 90% interval
    // that excludes the threshold bounds p by 0.05, which the first rank
    // of a family of two (α/2) cannot meet.
    let bootstrap = |id: &str, s: usize| {
        let mut c = wilson_check(id, s, 200);
        let (lo, hi) = wilson_interval(s, 200, 0.90);
        if let Some(e) = c.estimate.as_mut() {
            e.method = "clustered-bootstrap+wilson".into();
            e.trials = 3;
            e.confidence = 0.90;
            e.lower = lo;
            e.upper = hi;
        }
        c
    };
    let policy = policy_with(2, "holm", 0.8);
    let report = AcceptanceReport::new(
        model_subject(),
        vec![bootstrap("model.c0", 190), bootstrap("model.c1", 199)],
    );
    let results = evaluate(&policy, &[report]);
    for r in &results {
        let a = &r.adjustments[0];
        assert_eq!(a.p_method, "interval-bound");
        assert!((a.p_value - 0.05).abs() < 1e-9, "{a:?}");
        assert_eq!(r.outcome, RuleOutcome::Unresolved, "{results:?}");
    }
    // An exact estimate in the same family passes on its own p-value.
    let report = AcceptanceReport::new(
        model_subject(),
        vec![
            bootstrap("model.c0", 190),
            wilson_check("model.c1", 199, 200),
        ],
    );
    let results = evaluate(&policy, &[report]);
    assert_eq!(results[0].outcome, RuleOutcome::Satisfied, "{results:?}");
    assert_eq!(results[1].outcome, RuleOutcome::Satisfied, "{results:?}");

    // family_alpha needs a procedure, and must be a probability.
    assert!(
        Policy::parse("[policy]\nname=\"p\"\nrequire_all_checks_pass=true\nfamily_alpha=0.05\n")
            .is_err()
    );
    assert!(
        Policy::parse(
            "[policy]\nname=\"p\"\nrequire_all_checks_pass=true\nmultiplicity=\"holm\"\nfamily_alpha=1.5\n"
        )
        .is_err()
    );
}

// @req(CP-59)
#[test]
fn sequential_monitoring_keeps_false_alarms_at_five_percent_over_100_looks() {
    const SERIES: usize = 400;
    const LOOKS: u32 = 100;
    const N: usize = 1_000;
    let base = Binomial::new(N, 0.90);
    // The current rate sits exactly at the tolerated drop: an alarm is false.
    let cur = Binomial::new(N, 0.88);
    let mut rng = Rng::new(31);
    let alarm_rate = |sequential: bool, rng: &mut Rng| {
        let mut alarms = 0;
        for _ in 0..SERIES {
            let b = AcceptanceReport::new(
                model_subject(),
                vec![wilson_check("model.accuracy", base.draw(rng), N)],
            );
            let mut alarmed = false;
            for look in 1..=LOOKS {
                let c = AcceptanceReport::new(
                    model_subject(),
                    vec![wilson_check("model.accuracy", cur.draw(rng), N)],
                );
                let opts = MonitorOptions {
                    max_drop: 0.02,
                    confidence: 0.95,
                    look: sequential.then_some(look),
                };
                let out = monitor(&b, &c, "b", "c", &opts);
                if out
                    .report
                    .checks
                    .iter()
                    .any(|k| k.verdict == CheckVerdict::Fail)
                {
                    alarmed = true;
                    break;
                }
            }
            alarms += usize::from(alarmed);
        }
        alarms as f64 / SERIES as f64
    };
    let seq = alarm_rate(true, &mut rng);
    assert!(seq <= 0.05, "sequential false-alarm rate {seq}");
    // Positive control: 100 looks at a fixed 95% alarm far more often.
    let fixed = alarm_rate(false, &mut rng);
    assert!(
        fixed > seq && fixed > 0.1,
        "fixed-level false-alarm rate {fixed}"
    );
}
