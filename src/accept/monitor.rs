//! Production monitoring: drift between a baseline acceptance report and a
//! current one, for example the release evaluation against an evaluation of
//! sampled production traffic.
//!
//! The monitor does not gate a deploy. A confirmed regression opens an
//! incident (a JSON record for the caller's incident system).
//!
//! - Two rate estimates (values and intervals inside [0, 1]) are compared with
//!   an interval for the difference of two independent proportions, made as
//!   Newcombe's from bounds that are nowhere nearer to the value than Wilson's
//!   and than what the report's own interval implies ([`reach`]). An interval
//!   that is wider than that of so many items (a clustered one) counts as one
//!   of fewer items; one that is narrower is overruled, and the reason says
//!   so. Newcombe's own is too narrow near 100% where one side has few items
//!   and the other many, and so was a normal interval stretched to the level:
//!   a drop as large as the margin passed up to 6 times as often as stated,
//!   and 17 times over a series (1.0.0-rc.12 audit). Rates are read as
//!   higher-is-better. The checks drift when
//!   the whole interval is below `-max_drop`, hold when its lower bound is
//!   at least `-max_drop`, and are inconclusive otherwise. The samples are
//!   treated as independent, which holds for fresh production samples but
//!   not when both reports scored the same items: use `eval compare` for
//!   paired data.
//! - An estimate with a defect (zero-width interval, n = 0, …) on either
//!   side makes the drift check INCONCLUSIVE.
//! - Failed requests count as wrong answers in both reports. In the baseline
//!   that hides a drop, so what `errors` and `no_answer` (empty answers that
//!   were cut off) of its check say is taken both ways, as in `eval compare`:
//!   the lower bound of the difference takes those answers as right, the
//!   upper one as wrong. Of a slice that does not say it, all errors of its
//!   whole are, as far as it has wrong answers. A baseline that does not say
//!   at all how many failed is compared as it is, and the limitations name
//!   it. So they do where answers were cut off or are empty.
//! - With `look = Some(k)` the k-th monitoring run of a series spends only
//!   its share of the error rate ([`sequential_confidence`]), so repeated
//!   monitoring does not inflate false alarms.
//! - Any other check that passed in the baseline and fails now has
//!   regressed. One that is now inconclusive is reported as such.
//! - A check that is missing from the current report is inconclusive: the
//!   monitor cannot see it.

use crate::accept::eval::model::{ERRORS_EITHER_WAY, empty_baseline};
use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject,
};
use crate::accept::policy::percent;
use crate::accept::stats::{
    required_sample_size, sequential_confidence, wilson_interval_of, z_for_confidence,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// How [`difference_of_intervals`] is called in a report.
const METHOD: &str = "newcombe-of-intervals";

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

/// `e` if it is a rate: its value and bounds are in [0, 1], but for a rounding
/// error, which is taken off.
fn as_rate(e: &Estimate) -> Option<Estimate> {
    let within = |v: f64| (-1e-9..=1.0 + 1e-9).contains(&v).then(|| v.clamp(0.0, 1.0));
    Some(Estimate {
        value: within(e.value)?,
        lower: within(e.lower)?,
        upper: within(e.upper)?,
        ..e.clone()
    })
}

/// How far below and above its value the rate `e` can be at `confidence`: the
/// farther of two on each side. One is Wilson's bound for as many items as
/// make an interval as wide as the one of `e`, and never for more than it has.
/// The other is the interval of `e` stretched to the level, taken as if its
/// longer side were on both: near 0 and 1 the shorter one says nothing of a
/// value that is a little further in.
fn reach(e: &Estimate, confidence: f64) -> (f64, f64) {
    // A Wilson interval is that of the value and `n`, whatever is written.
    let (lower, upper) = match e.method.as_str() {
        "wilson" => wilson_interval_of(e.value, e.n, e.confidence),
        _ => (e.lower, e.upper),
    };
    let half = (upper - lower) / 2.0;
    let n = required_sample_size(e.value, half, e.confidence).min(e.n);
    let (lo, hi) = wilson_interval_of(e.value, n, confidence);
    let stretch = z_for_confidence(confidence) / z_for_confidence(e.confidence);
    let own = |side: f64| side.max(half) * stretch;
    (
        (e.value - lo).max(own(e.value - lower)),
        (hi - e.value).max(own(upper - e.value)),
    )
}

/// Difference `current − baseline` of two rate estimates, combined from their
/// [`reach`] as in Newcombe's method.
fn difference_of_intervals(be: &Estimate, ce: &Estimate, confidence: f64) -> (f64, f64, f64) {
    let ((b_down, b_up), (c_down, c_up)) = (reach(be, confidence), reach(ce, confidence));
    let d = ce.value - be.value;
    (d, d - c_down.hypot(b_up), d + c_up.hypot(b_down))
}

/// What would settle an open comparison with the baseline `be`. More current
/// items do not where the baseline alone can be further off than the margin.
fn sample_more(be: &Estimate, max_drop: f64, confidence: f64) -> String {
    if max_drop <= 0.0 || reach(be, confidence).1 <= max_drop {
        return "sample more".into();
    }
    // As `reach` stretches the interval; of a clustered one it says too few.
    let margin = max_drop * z_for_confidence(be.confidence) / z_for_confidence(confidence);
    let least = required_sample_size(be.value, margin, be.confidence);
    let least = if least > be.n {
        format!(" (at least {least})")
    } else {
        String::new()
    };
    format!(
        "the baseline has too few items: at the same score now, no number of current ones can show that it did not. Make the baseline report with more items{least}"
    )
}

/// What to say of the interval of `e` if it is narrower than so many answers,
/// each right or wrong, allow: [`reach`] then goes by their number. The scores
/// of another tool can be finer than that, but nothing in a report shows it.
fn overruled(e: &Estimate) -> Option<String> {
    let (lo, hi) = wilson_interval_of(e.value, e.n, e.confidence);
    // Not where its bounds were only written with fewer digits.
    (e.upper - e.lower < (hi - lo) * 0.99).then(|| {
        format!(
            "states [{:.4}, {:.4}] ({}), which is narrower than {} answers that are right or wrong allow: it was compared as [{lo:.4}, {hi:.4}]",
            e.lower, e.upper, e.method, e.n
        )
    })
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

/// A count that the report of `c` states.
fn stated(c: &Check, key: &str) -> Option<f64> {
    let n = c.measurements.get(key).copied();
    n.filter(|n| n.is_finite() && *n >= 0.0)
}

/// The answers of a baseline that failed.
#[derive(Clone, Copy)]
struct Failed {
    /// Of all answers behind the estimate.
    share: f64,
    /// Whether there may be fewer.
    at_most: bool,
}

/// Those behind the estimate of `c`, if the report says so. Slices do since
/// 1.0.0-rc.12; before, only their whole did.
fn failed_in(report: &AcceptanceReport, c: &Check, e: &Estimate) -> Option<Failed> {
    // Those of an agent's harness are in no estimate, and with one the check
    // is inconclusive. The labels of a judge are no requests that can fail.
    if c.measurements.contains_key("harness_errors") || c.kind == EvidenceKind::Judgment {
        return Some(Failed {
            share: 0.0,
            at_most: false,
        });
    }
    let failed = |c: &Check| Some(stated(c, "errors")? + stated(c, "no_answer").unwrap_or(0.0));
    let all = (e.n.max(1) * e.trials.max(1)) as f64;
    let (errors, at_most) = match failed(c) {
        Some(errors) => (errors, false),
        None => {
            let whole = [".slice.", ".worst_slice."]
                .iter()
                .find_map(|part| Some(c.id.split_once(part)?.0))?;
            // Of several with the id, the one with most.
            let whole = report.checks.iter().filter(|x| x.id == whole).map(failed);
            let errors = whole.reduce(|a, b| Some(a?.max(b?))).flatten()?;
            // Each is a wrong answer.
            (errors.min((1.0 - e.value) * all), errors > 0.0)
        }
    };
    Some(Failed {
        share: (errors / all).clamp(0.0, 1.0),
        at_most,
    })
}

/// `e` as if the `share` of its answers that are errors had been right.
fn as_if_right(e: &Estimate, share: f64) -> Estimate {
    let value = (e.value + share).min(1.0);
    // As wide as it was, or as that of this rate, whichever is wider; and
    // still a rate.
    let (lo, hi) = wilson_interval_of(value, e.n, e.confidence);
    let upper = hi.max(value + (e.upper - e.value)).min(1.0);
    let lower = lo.min(upper - (e.upper - e.lower)).max(0.0);
    Estimate {
        value,
        lower,
        upper,
        ..e.clone()
    }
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
    let mut errors_unknown: Vec<&str> = Vec::new();
    let mut baseline_doubtful: Vec<&str> = Vec::new();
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
                as_rate(be).zip(as_rate(ce)).map(|(be, ce)| {
                    let (d, mut lo, hi) = difference_of_intervals(&be, &ce, confidence);
                    let errors = failed_in(baseline, b, &be);
                    let some = errors.filter(|failed| failed.share > 0.0);
                    if let Some(failed) = some {
                        let right = as_if_right(&be, failed.share);
                        lo = lo.min(difference_of_intervals(&right, &ce, confidence).1);
                    }
                    (be, ce, (d, lo, hi), errors)
                })
            }
            _ => None,
        };
        if let Some((be, ce, (d, lo, hi), errors)) = stat {
            let failed = errors.filter(|failed| failed.share > 0.0);
            if errors.is_none() {
                errors_unknown.push(&b.id);
            }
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
                method: match failed {
                    Some(_) => format!("{METHOD}{ERRORS_EITHER_WAY}"),
                    None => METHOD.into(),
                },
                // `n` is the current sample's, so is the dataset.
                dataset_digest: ce.dataset_digest.clone(),
            });
            let mut ci = format!("Δ={d:+.4} [{lo:+.4}, {hi:+.4}]");
            if let Some(Failed { share, at_most }) = failed {
                let all = be.n * be.trials.max(1);
                let n = (share * all as f64).round();
                k = k.measure("baseline_errors", n);
                let up_to = if at_most { "up to " } else { "" };
                ci.push_str(&format!(
                    " (the baseline has no answer for {up_to}{n:.0} of {all}: the lower bound takes them as right, the upper bound as wrong)"
                ));
            }
            k = if hi < -opts.max_drop {
                k.verdict(CheckVerdict::Fail)
                    .reason(format!("{ci}: dropped by more than {}", opts.max_drop))
            } else if lo >= -opts.max_drop {
                k.verdict(CheckVerdict::Pass)
                    .reason(format!("{ci}: within {}", opts.max_drop))
            } else {
                let next = match failed {
                    Some(Failed { at_most: true, .. }) => {
                        "make the baseline report again: it then says how many failed here".into()
                    }
                    Some(_) => "make the baseline report again without failed requests".into(),
                    None => sample_more(&be, opts.max_drop, confidence),
                };
                k.verdict(CheckVerdict::Inconclusive).reason(format!(
                    "{ci}: cannot tell whether it dropped by more than {}; {next}",
                    opts.max_drop
                ))
            };
            for (side, e) in [("baseline", &be), ("current", &ce)] {
                if let Some(why) = overruled(e) {
                    k = k.reason(format!("the {side} report {why}"));
                }
            }
            let doubtful = ["cut_off", "empty"].map(|key| stated(b, key).filter(|n| *n > 0.0));
            if let Some(cut) = doubtful[0] {
                k = k.measure("baseline_cut_off", cut).reason(format!(
                    "{}{cut} answer(s) of the baseline were cut off by the length limit or a content filter: where they count as wrong, they can hide a drop",
                    crate::limitations::MARK
                ));
            }
            if let Some(empty) = doubtful[1] {
                k = k
                    .measure("baseline_empty", empty)
                    .reason(empty_baseline(empty as usize));
            }
            if doubtful.iter().any(Option::is_some) {
                baseline_doubtful.push(&b.id);
            }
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
        "Proportions are compared as independent samples (Newcombe, with the wider of the interval that a report states and the one that its number of items allows); for the same items use `eval compare`".into(),
        "Rates are read as higher-is-better; a metric where lower is better is not monitored correctly".into(),
        "Only checks present in the baseline are monitored".into(),
    ];
    if !errors_unknown.is_empty() {
        report.limitations.push(format!(
            "the baseline does not say how many requests failed (`errors`) for {}: if some did, they count as wrong answers there and can hide a drop",
            super::gate::few(&errors_unknown)
        ));
    }
    if !baseline_doubtful.is_empty() {
        report.limitations.push(format!(
            "the baseline has answers that were cut off or are empty, for {}: where they count as wrong, they can hide a drop",
            super::gate::few(&baseline_doubtful)
        ));
    }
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
