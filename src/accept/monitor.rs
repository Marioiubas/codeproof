//! Production monitoring: drift between a baseline acceptance report and a
//! current one, for example the release evaluation against an evaluation of
//! sampled production traffic.
//!
//! The monitor does not gate a deploy. A confirmed regression opens an
//! incident (a JSON record for the caller's incident system).
//!
//! - A proportion estimate (Wilson) is compared with Newcombe's interval for
//!   the difference of two independent proportions. The checks drift when
//!   the whole interval is below `-max_drop`, hold when its lower bound is
//!   at least `-max_drop`, and are inconclusive otherwise. The samples are
//!   treated as independent, which holds for fresh production samples but
//!   not when both reports scored the same items: use `eval compare` for
//!   paired data.
//! - Any other check that passed in the baseline and fails now has
//!   regressed. One that is now inconclusive is reported as such.
//! - A check that is missing from the current report is inconclusive: the
//!   monitor cannot see it.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject,
};
use crate::accept::stats::wilson_interval;
use serde::Serialize;

#[derive(Debug, Clone, Copy)]
pub struct MonitorOptions {
    /// Largest tolerated drop in a proportion (0.02 = two points).
    pub max_drop: f64,
    pub confidence: f64,
}

impl Default for MonitorOptions {
    fn default() -> Self {
        Self {
            max_drop: 0.02,
            confidence: 0.95,
        }
    }
}

/// Newcombe's hybrid score interval for `p1 - p2` (method 10).
pub fn newcombe_difference(
    s1: usize,
    n1: usize,
    s2: usize,
    n2: usize,
    confidence: f64,
) -> (f64, f64, f64) {
    let p1 = s1 as f64 / n1 as f64;
    let p2 = s2 as f64 / n2 as f64;
    let (l1, u1) = wilson_interval(s1, n1, confidence);
    let (l2, u2) = wilson_interval(s2, n2, confidence);
    let d = p1 - p2;
    let lo = d - ((p1 - l1).powi(2) + (u2 - p2).powi(2)).sqrt();
    let hi = d + ((u1 - p1).powi(2) + (p2 - l2).powi(2)).sqrt();
    (d, lo, hi)
}

fn proportion(e: &Estimate) -> Option<(usize, usize)> {
    if e.method != "wilson" || e.n == 0 || !(0.0..=1.0).contains(&e.value) {
        return None;
    }
    Some(((e.value * e.n as f64).round() as usize, e.n))
}

#[derive(Debug, Clone, Serialize)]
pub struct Incident {
    pub schema: &'static str,
    pub subject: Subject,
    pub baseline_digest: String,
    pub current_digest: String,
    pub regressions: Vec<IncidentItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncidentItem {
    pub check: String,
    pub reasons: Vec<String>,
}

pub struct MonitorOutcome {
    pub report: AcceptanceReport,
    pub incident: Option<Incident>,
}

pub fn monitor(
    baseline: &AcceptanceReport,
    current: &AcceptanceReport,
    baseline_digest: &str,
    current_digest: &str,
    opts: &MonitorOptions,
) -> MonitorOutcome {
    let mut checks = Vec::new();
    for b in &baseline.checks {
        if b.verdict == CheckVerdict::Info && b.estimate.is_none() {
            continue;
        }
        let id = format!("monitor.drift.{}", b.id);
        let Some(c) = current.checks.iter().find(|c| c.id == b.id) else {
            checks.push(
                Check::new(id, format!("Drift of `{}`", b.id), b.kind)
                    .verdict(CheckVerdict::Inconclusive)
                    .reason("the check is missing from the current report"),
            );
            continue;
        };
        let stat = match (&b.estimate, &c.estimate) {
            (Some(be), Some(ce)) if be.metric == ce.metric => proportion(be)
                .zip(proportion(ce))
                .map(|(bp, cp)| (be, cp, bp)),
            _ => None,
        };
        if let Some((be, (cs, cn), (bs, bn))) = stat {
            let (d, lo, hi) = newcombe_difference(cs, cn, bs, bn, opts.confidence);
            let mut k = Check::new(
                id,
                format!("Drift of `{}` ({})", b.id, be.metric),
                EvidenceKind::Statistical,
            )
            .measure("baseline", bs as f64 / bn as f64)
            .measure("current", cs as f64 / cn as f64)
            .measure("baseline_n", bn as f64)
            .measure("current_n", cn as f64)
            .measure("max_drop", opts.max_drop)
            .attr("metric", be.metric.clone());
            k.estimate = Some(Estimate {
                metric: format!("delta_{}", be.metric),
                value: d,
                lower: lo,
                upper: hi,
                confidence: opts.confidence,
                n: cn,
                trials: 1,
                method: "newcombe".into(),
                dataset_digest: None,
            });
            let ci = format!("Δ={d:+.4} [{lo:+.4}, {hi:+.4}]");
            k = if hi < -opts.max_drop {
                k.verdict(CheckVerdict::Fail)
                    .reason(format!("{ci}: dropped by more than {}", opts.max_drop))
            } else if lo >= -opts.max_drop {
                k.verdict(CheckVerdict::Pass)
                    .reason(format!("{ci}: within {}", opts.max_drop))
            } else {
                k.verdict(CheckVerdict::Inconclusive).reason(format!(
                    "{ci}: cannot tell whether it dropped by more than {}; sample more",
                    opts.max_drop
                ))
            };
            checks.push(k);
            continue;
        }
        if b.estimate.is_some() || c.estimate.is_some() {
            // An estimate we cannot compare must not fall through to the
            // verdict comparison: (Info, Info) would read as "no drift".
            let describe = |e: &Option<Estimate>| match e {
                Some(e) => format!("{} ({})", e.metric, e.method),
                None => "no estimate".into(),
            };
            checks.push(
                Check::new(
                    id,
                    format!("Drift of `{}`", b.id),
                    EvidenceKind::Statistical,
                )
                .verdict(CheckVerdict::Inconclusive)
                .reason(format!(
                    "the estimates are not comparable: baseline {} vs current {}",
                    describe(&b.estimate),
                    describe(&c.estimate)
                )),
            );
            continue;
        }
        let mut k = Check::new(id, format!("Drift of `{}`", b.id), c.kind)
            .attr("baseline_verdict", b.verdict.label())
            .attr("current_verdict", c.verdict.label());
        k = match (b.verdict, c.verdict) {
            (CheckVerdict::Pass, CheckVerdict::Fail) => {
                let mut k = k
                    .verdict(CheckVerdict::Fail)
                    .reason("passed in the baseline, fails now");
                for r in c.reasons.iter().take(3) {
                    k = k.reason(r.clone());
                }
                k
            }
            (_, CheckVerdict::Inconclusive) => k
                .verdict(CheckVerdict::Inconclusive)
                .reason("the current result is inconclusive"),
            (_, CheckVerdict::Fail) => k
                .verdict(CheckVerdict::Fail)
                .reason("fails now (and did not pass in the baseline)"),
            (_, CheckVerdict::Pass) => k.verdict(CheckVerdict::Pass),
            _ => k
                .verdict(CheckVerdict::Inconclusive)
                .reason("no comparison was possible: the current check neither passes nor carries a comparable estimate"),
        };
        checks.push(k);
    }
    let mut report = AcceptanceReport::new(current.subject.clone(), checks);
    report.limitations = vec![
        "Proportions are compared as independent samples (Newcombe); for the same items use `eval compare`".into(),
        "Only checks present in the baseline are monitored".into(),
    ];
    report.refresh_verdict();
    let regressions: Vec<IncidentItem> = report
        .checks
        .iter()
        .filter(|c| c.verdict == CheckVerdict::Fail)
        .map(|c| IncidentItem {
            check: c.id.clone(),
            reasons: c.reasons.clone(),
        })
        .collect();
    let incident = (!regressions.is_empty()).then(|| Incident {
        schema: "codeproof-incident/1",
        subject: current.subject.clone(),
        baseline_digest: baseline_digest.to_string(),
        current_digest: current_digest.to_string(),
        regressions,
    });
    MonitorOutcome { report, incident }
}
