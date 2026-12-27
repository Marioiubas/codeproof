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
//! - Any other pair of rate estimates (values and intervals inside
//!   [0, 1], e.g. a clustered bootstrap over repeated trials) is compared
//!   through the uncertainty each interval reports: the standard error is
//!   read back from the interval's half-width at its own confidence level,
//!   and the difference gets a normal interval from the two. That keeps the
//!   clustering a trials-based interval accounted for, which re-deriving
//!   counts from `value × n` would throw away. Rates are read as
//!   higher-is-better.
//! - An estimate with a defect (zero-width interval, n = 0, …) on either
//!   side makes the drift check INCONCLUSIVE.
//! - With `look = Some(k)` the k-th monitoring run of a series spends only
//!   its share of the error rate ([`sequential_confidence`]), so repeated
//!   monitoring does not inflate false alarms.
//! - Any other check that passed in the baseline and fails now has
//!   regressed. One that is now inconclusive is reported as such.
//! - A check that is missing from the current report is inconclusive: the
//!   monitor cannot see it.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject,
};
use crate::accept::policy::percent;
use crate::accept::stats::{sequential_confidence, wilson_interval_of, z_for_confidence};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy)]
pub struct MonitorOptions {
    /// Largest tolerated drop in a proportion (0.02 = two points).
    pub max_drop: f64,
    pub confidence: f64,
    /// 1-based index of this run in a series of repeated monitoring runs
    /// over the same baseline. `None` treats the run as a one-off look.
    pub look: Option<u32>,
}

impl Default for MonitorOptions {
    fn default() -> Self {
        Self {
            max_drop: 0.02,
            confidence: 0.95,
            look: None,
        }
    }
}

fn is_rate(e: &Estimate) -> bool {
    [e.value, e.lower, e.upper]
        .iter()
        .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

/// Difference `current − baseline` of two rate estimates, with a normal
/// interval built from the standard errors their own intervals imply.
fn se_difference(be: &Estimate, ce: &Estimate, confidence: f64) -> (f64, f64, f64) {
    let se = |e: &Estimate| (e.upper - e.lower) / (2.0 * z_for_confidence(e.confidence));
    let d = ce.value - be.value;
    let half = z_for_confidence(confidence) * (se(be).powi(2) + se(ce).powi(2)).sqrt();
    (d, d - half, d + half)
}

/// Newcombe's hybrid score interval for `p1 - p2` (method 10).
pub fn newcombe_difference(
    s1: usize,
    n1: usize,
    s2: usize,
    n2: usize,
    confidence: f64,
) -> (f64, f64, f64) {
    let share = |s: usize, n: usize| (s as f64 / n as f64, n);
    newcombe_difference_of(share(s1, n1), share(s2, n2), confidence)
}

/// [`newcombe_difference`] of two shares, each with its number of items. They
/// need not be of whole ones ([`wilson_interval_of`]).
pub fn newcombe_difference_of(
    (p1, n1): (f64, usize),
    (p2, n2): (f64, usize),
    confidence: f64,
) -> (f64, f64, f64) {
    let (l1, u1) = wilson_interval_of(p1, n1, confidence);
    let (l2, u2) = wilson_interval_of(p2, n2, confidence);
    let d = p1 - p2;
    let lo = d - ((p1 - l1).powi(2) + (u2 - p2).powi(2)).sqrt();
    let hi = d + ((u1 - p1).powi(2) + (p2 - l2).powi(2)).sqrt();
    (d, lo, hi)
}

/// The share as it was reported, and of how many.
fn proportion(e: &Estimate) -> Option<(f64, usize)> {
    (e.method == "wilson" && e.n > 0 && (0.0..=1.0).contains(&e.value)).then_some((e.value, e.n))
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

/// Each check of the baseline with the one of `current` it is compared
/// with. An id may be there more than once (the same file checked twice, two
/// reports merged): comparing all of them with the first would hide what
/// became of the others (1.0.0-rc.5 audit). They are told apart by their
/// title, then by their order, and one more than in the baseline is compared
/// with the first.
fn pairs<'a>(
    baseline: &'a AcceptanceReport,
    current: &'a AcceptanceReport,
) -> Vec<(&'a Check, Option<&'a Check>)> {
    let mut now: BTreeMap<&str, Vec<&Check>> = BTreeMap::new();
    for c in &current.checks {
        now.entry(&c.id).or_default().push(c);
    }
    let mut pairs: Vec<(&Check, Option<&Check>)> =
        baseline.checks.iter().map(|b| (b, None)).collect();
    for same_title in [true, false] {
        for (b, c) in pairs.iter_mut().filter(|(_, c)| c.is_none()) {
            if let Some(left) = now.get_mut(b.id.as_str())
                && let Some(i) = left.iter().position(|c| !same_title || c.title == b.title)
            {
                *c = Some(left.remove(i));
            }
        }
    }
    let mut more = Vec::new();
    for (b, _) in &pairs {
        let left = now.remove(b.id.as_str()).unwrap_or_default();
        more.extend(left.into_iter().map(|c| (*b, Some(c))));
    }
    pairs.extend(more);
    pairs
}

pub fn monitor(
    baseline: &AcceptanceReport,
    current: &AcceptanceReport,
    baseline_digest: &str,
    current_digest: &str,
    opts: &MonitorOptions,
) -> MonitorOutcome {
    let confidence = match opts.look {
        Some(k) => sequential_confidence(opts.confidence, k),
        None => opts.confidence,
    };
    let mut checks = Vec::new();
    for (b, c) in pairs(baseline, current) {
        if b.verdict == CheckVerdict::Info && b.estimate.is_none() {
            continue;
        }
        let id = format!("monitor.drift.{}", b.id);
        let Some(c) = c else {
            checks.push(
                Check::new(id, format!("Drift of `{}`", b.id), b.kind)
                    .verdict(CheckVerdict::Inconclusive)
                    .reason("the check is missing from the current report"),
            );
            continue;
        };
        let defects: Vec<String> = match (&b.estimate, &c.estimate) {
            (Some(be), Some(ce)) if be.metric == ce.metric => be
                .defects()
                .into_iter()
                .map(|d| format!("baseline {d}"))
                .chain(ce.defects().into_iter().map(|d| format!("current {d}")))
                .collect(),
            _ => Vec::new(),
        };
        if let (false, Some(be)) = (defects.is_empty(), &b.estimate) {
            let mut k = Check::new(
                id,
                format!("Drift of `{}` ({})", b.id, be.metric),
                EvidenceKind::Statistical,
            )
            .verdict(CheckVerdict::Inconclusive);
            for d in defects {
                k = k.reason(format!("unusable estimate: {d}"));
            }
            checks.push(k);
            continue;
        }
        let stat = match (&b.estimate, &c.estimate) {
            (Some(be), Some(ce)) if be.metric == ce.metric => {
                if let (Some(was), Some(is)) = (proportion(be), proportion(ce)) {
                    let (d, lo, hi) = newcombe_difference_of(is, was, confidence);
                    Some((be, ce, d, lo, hi, "newcombe"))
                } else if is_rate(be) && is_rate(ce) {
                    let (d, lo, hi) = se_difference(be, ce, confidence);
                    Some((be, ce, d, lo, hi, "interval-se-difference"))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((be, ce, d, lo, hi, method)) = stat {
            let mut k = Check::new(
                id,
                format!("Drift of `{}` ({})", b.id, be.metric),
                EvidenceKind::Statistical,
            )
            .measure("baseline", be.value)
            .measure("current", ce.value)
            .measure("baseline_n", be.n as f64)
            .measure("current_n", ce.n as f64)
            .measure("max_drop", opts.max_drop)
            .attr("metric", be.metric.clone());
            if let Some(look) = opts.look {
                k = k
                    .measure("look", f64::from(look))
                    .measure("nominal_confidence", opts.confidence)
                    .reason(format!(
                        "look {look} of a monitoring series: interval at {confidence:.6} so the series keeps {}% overall",
                        percent(opts.confidence)
                    ));
            }
            k.estimate = Some(Estimate {
                metric: format!("delta_{}", be.metric),
                value: d,
                lower: lo.max(-1.0),
                upper: hi.min(1.0),
                confidence,
                n: ce.n,
                trials: ce.trials.max(1),
                method: method.into(),
                // `n` is the current sample's, so is the dataset.
                dataset_digest: ce.dataset_digest.clone(),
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
            // An estimate from a check that was itself inconclusive (a
            // runner that did not finish, a judge below its agreement
            // threshold) cannot show that nothing drifted, nor that
            // something did.
            for (side, src) in [("baseline", b), ("current", c)] {
                if src.verdict == CheckVerdict::Inconclusive {
                    k.verdict = CheckVerdict::Inconclusive;
                    k = k.reason(format!(
                        "the {side} check is inconclusive: {}",
                        src.reasons
                            .first()
                            .map(String::as_str)
                            .unwrap_or("no reason given")
                    ));
                }
            }
            // A drop within the margin can still cross the check's own
            // threshold: what passed and fails now is a regression.
            if b.verdict == CheckVerdict::Pass && c.verdict == CheckVerdict::Fail {
                k.verdict = CheckVerdict::Fail;
                k = k.reason("passed in the baseline, fails now");
                for r in c.reasons.iter().take(3) {
                    k = k.reason(r.clone());
                }
            }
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
                    "the estimates are not comparable rates: baseline {} vs current {}",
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
        "Proportions are compared as independent samples (Newcombe, or the standard errors the intervals imply); for the same items use `eval compare`".into(),
        "Rates are read as higher-is-better; a metric where lower is better is not monitored correctly".into(),
        "Only checks present in the baseline are monitored".into(),
    ];
    let (was, is) = (&baseline.subject, &current.subject);
    if (was.kind, &was.name) != (is.kind, &is.name) {
        report.limitations.push(format!(
            "the baseline is about {} {:?} and the current report about {} {:?}: a comparison of the two says nothing of drift, unless it was renamed",
            was.kind.label(),
            was.name,
            is.kind.label(),
            is.name
        ));
    }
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
