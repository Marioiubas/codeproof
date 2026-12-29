//! v1.0.0-rc.13: what an evaluation says holds where a score is near 100 %,
//! where requests failed and where the items are copies (CP-80, area B of the
//! 1.0.0-rc.12 audit). Every case is beside a control.

use codeproof::accept::eval::{dataset, model};
use codeproof::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, Estimate, EvidenceKind, Subject, SubjectKind,
};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use codeproof::accept::{monitor, stats, translog};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const PASS: CheckVerdict = CheckVerdict::Pass;
const FAIL: CheckVerdict = CheckVerdict::Fail;
const OPEN: CheckVerdict = CheckVerdict::Inconclusive;
const INFO: CheckVerdict = CheckVerdict::Info;
const TRIALS: &str = "clustered-bootstrap+wilson";
const EXACT: &str = "clopper-pearson-of-items+wilson";

/// The share `right` of `n` with the interval that `items` of them would have.
fn share(right: usize, n: usize, items: usize, level: f64, method: &str) -> Estimate {
    let value = right as f64 / n as f64;
    let (lower, upper) = stats::wilson_interval_of(value, items, level);
    Estimate {
        metric: "exact_match".into(),
        value,
        lower,
        upper,
        confidence: level,
        n,
        trials: if method == "wilson" { 1 } else { 3 },
        method: method.into(),
        dataset_digest: None,
    }
}

fn report(id: &str, e: &Estimate, errors: usize) -> AcceptanceReport {
    let mut c = Check::new(id, "t", EvidenceKind::Statistical)
        .measure("errors", errors as f64)
        .verdict(INFO);
    c.estimate = Some(e.clone());
    let of = Subject {
        kind: SubjectKind::Model,
        name: "m".into(),
        version: None,
        digest: None,
    };
    AcceptanceReport::new(of, vec![c])
}

/// What `monitor` makes of the two.
fn drift(
    base: (&Estimate, usize),
    now: &Estimate,
    (max_drop, confidence, look): (f64, f64, Option<u32>),
) -> Check {
    let id = "model.exact_match.slice.lang.en";
    let options = monitor::MonitorOptions {
        max_drop,
        confidence,
        look,
    };
    let (b, c) = (report(id, base.0, base.1), report(id, now, 0));
    let mut r = monitor::monitor(&b, &c, "b", "c", &options).report;
    r.checks.remove(0)
}

fn binomial(n: usize, p: f64) -> Vec<f64> {
    let tail = |k| stats::binomial_upper_tail(k, n, p);
    (0..=n).map(|k| (tail(k) - tail(k + 1)).max(0.0)).collect()
}

/// How often a sample of `n` whose true rate is `max_drop` below `rate`, the
/// true one of the baseline of `n_base`, gets the verdict `wrong`: at one look,
/// and at any of `looks`. Every outcome is added up.
fn wrong_verdicts(
    wrong: CheckVerdict,
    (n_base, n, rate): (usize, usize, f64),
    (max_drop, level): (f64, f64),
    looks: u32,
    method: &str,
) -> (f64, f64) {
    let now = binomial(n, rate - max_drop);
    let (mut once, mut ever) = (0.0, 0.0);
    for (right, p) in binomial(n_base, rate).into_iter().enumerate() {
        if p < 1e-6 {
            continue;
        }
        let base = share(right, n_base, n_base, 0.95, method);
        let at = |look| {
            let got = |k: usize| {
                let now = share(k, n, n, 0.95, method);
                drift((&base, 0), &now, (max_drop, level, look)).verdict == wrong
            };
            // More right answers never speak for a drop.
            let up = wrong == PASS;
            let (mut lo, mut hi) = (0, n + 1);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if got(mid) == up {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            let part = if up { &now[lo..] } else { &now[..lo] };
            part.iter().sum::<f64>()
        };
        once += p * at(None);
        let never: f64 = (1..=looks).map(|k| 1.0 - at(Some(k))).product();
        ever += p * (1.0 - never);
    }
    (once, ever)
}

// The interval of a report of `eval trials` was read as a normal one and
// stretched to the level of the look. Near 100 % that is far too narrow on the
// side that matters: with a baseline of 1000 of 1000 and 95 items now, a drop
// as large as the margin passed 14.7 % of the time, where 2.5 % are promised,
// and at any of 52 looks 43.5 %.
// @req(CP-80)
#[test]
fn a_drop_as_large_as_the_margin_passes_no_more_often_than_stated() {
    for (sizes, of) in [
        ((1000, 95, 1.0), (0.02, 0.95)),
        ((1000, 150, 1.0), (0.02, 0.95)),
        ((1000, 60, 1.0), (0.05, 0.95)),
        ((1000, 60, 1.0), (0.05, 0.99)),
        ((1000, 300, 1.0), (0.02, 0.99)),
        ((1000, 60, 0.98), (0.05, 0.95)),
        ((200, 200, 0.99), (0.05, 0.95)),
        ((60, 300, 0.98), (0.05, 0.95)),
        ((150, 60, 0.9), (0.05, 0.99)),
        ((100, 100, 0.5), (0.05, 0.95)),
        // Plain shares, few against many: .051, .068 and .038 before.
        ((60, 1000, 0.99), (0.02, 0.95)),
        ((20, 5000, 0.99), (0.02, 0.95)),
        ((60, 1000, 0.99), (0.02, 0.99)),
    ] {
        let promised = (1.0 - of.1) / 2.0;
        for wrong in [PASS, FAIL] {
            let looks = if sizes.2 == 1.0 { 52 } else { 10 };
            let method = match sizes.0 {
                200 => EXACT,
                20 | 60 if sizes.1 >= 1000 => "wilson",
                _ => TRIALS,
            };
            let (once, ever) = wrong_verdicts(wrong, sizes, of, looks, method);
            let case = format!("{wrong:?} {sizes:?} {of:?}: {once:.4} {ever:.4}");
            // As exact as Newcombe's interval is at 50 %.
            assert!(once <= promised * 1.15, "{case}");
            assert!(ever <= promised, "{case}");
        }
    }
    // Enough items without a drop still pass, at a later look, too.
    for (n, look) in [(1000, None), (1000, Some(1)), (2000, Some(10))] {
        let all = share(n, n, n, 0.95, TRIALS);
        let got = drift((&all, 0), &all, (0.02, 0.95, look));
        assert_eq!(got.verdict, PASS, "{:?}", got.reasons);
        // And a real drop is seen.
        let less = share(n - n / 10, n, n, 0.95, TRIALS);
        let got = drift((&all, 0), &less, (0.02, 0.95, look));
        assert_eq!(got.verdict, FAIL, "{:?}", got.reasons);
    }
}

// The rule behind it: no bound is nearer than that of Newcombe for so many
// items, nor than the interval of either report, however it was made.
// @req(CP-80)
#[test]
fn the_interval_of_a_difference_is_no_narrower_than_what_it_is_made_of() {
    let level = 0.95;
    for (was, is) in [
        ("wilson", TRIALS),
        (TRIALS, "wilson"),
        (TRIALS, TRIALS),
        (EXACT, TRIALS),
        // A tool of its own, whose 1000 answers are of 50 conversations.
        ("cluster-robust", "cluster-robust"),
        ("wilson", "wilson"),
    ] {
        for (b, c) in [(1000, 1000), (1000, 950), (985, 990), (500, 480), (20, 0)] {
            for (at, look) in [(0.95, None), (0.99, None), (0.95, Some(7))] {
                let items = if was == "cluster-robust" { 50 } else { 1000 };
                let base = share(b, 1000, items, level, was);
                let now = share(c, 1000, items, level, is);
                let got = drift((&base, 0), &now, (0.02, at, look));
                let e = got.estimate.unwrap();
                let case = format!("{was} {is} {b} {c} {look:?}: {e:?}");
                assert_eq!(e.method, "newcombe-of-intervals", "{case}");
                let (d, lo, hi) = monitor::newcombe_difference_of(
                    (now.value, items),
                    (base.value, items),
                    e.confidence,
                );
                assert!((e.value - d).abs() < 1e-12, "{case}");
                assert!(e.lower <= lo.max(-1.0) + 1e-9, "{case}: {lo}");
                assert!(e.upper >= hi.min(1.0) - 1e-9, "{case}: {hi}");
                assert!(d - e.lower >= now.value - now.lower - 1e-9, "{case}");
                assert!(e.upper - d >= now.upper - now.value - 1e-9, "{case}");
                // With failed requests in the baseline, further out only below.
                let failed = drift((&base, 30), &now, (0.02, at, look));
                let f = failed.estimate.unwrap();
                assert_eq!(f.upper, e.upper, "{case}");
                let hidden = (1.0 - base.value).min(0.01);
                assert!(f.lower <= e.lower, "{case}: {f:?}");
                assert!(f.lower <= d - hidden + 1e-9, "{case}: {f:?}");
                assert!(f.method.starts_with(&e.method), "{case}");
            }
        }
    }
}

// A report of another tool can state a narrower interval than so many right or
// wrong answers allow. It was compared as a wider one, and nothing said so.
// @req(CP-80)
#[test]
fn an_interval_that_is_overruled_is_named() {
    // `items`: as how many the 400 answers count in the stated interval.
    for (items, method, named) in [
        (4000, "bootstrap", true),
        (4000, "wilson", true),
        (400, "bootstrap", false),
        (400, "wilson", false),
        (50, "cluster-robust", false),
    ] {
        let fine = share(400, 400, 400, 0.95, "wilson");
        let other = share(380, 400, items, 0.95, method);
        for (base, now, side) in [(&fine, &other, "current"), (&other, &fine, "baseline")] {
            let got = drift((base, 0), now, (0.2, 0.95, None));
            let of: Vec<_> = got
                .reasons
                .iter()
                .filter(|r| r.contains("narrower"))
                .collect();
            let case = format!("{items} {method} {side}: {:?}", got.reasons);
            assert_eq!(of.len(), usize::from(named), "{case}");
            for why in of {
                assert!(
                    why.starts_with(&format!("the {side} report states [")),
                    "{case}"
                );
                assert!(why.contains("than 400 answers"), "{case}");
            }
            assert_eq!(got.verdict, PASS, "{case}");
        }
    }
}

// "Sample more" sent the reader to the current side where the baseline was too
// small for any number of items there.
// @req(CP-80)
#[test]
fn a_baseline_that_is_too_small_is_what_the_reason_asks_for() {
    let all = |n: usize, method: &str| share(n, n, n, 0.95, method);
    for (base, now, look, least) in [
        (60, 1_000_000, None, Some(93)),
        (92, 1_000_000, None, Some(93)),
        (150, 1_000_000, Some(10), Some(174)),
        // Here the current side decides.
        (93, 300, None, None),
        (100, 300, None, None),
        (1000, 60, None, None),
    ] {
        for method in ["wilson", TRIALS] {
            let at = |base: usize, now: usize| {
                drift(
                    (&all(base, method), 0),
                    &all(now, method),
                    (0.02, 0.95, look),
                )
            };
            let got = at(base, now);
            let case = format!("{base} {now} {look:?}: {:?}", got.reasons);
            assert_eq!(got.verdict, OPEN, "{case}");
            let said = got.reasons.join(" ");
            assert_eq!(said.contains("sample more"), least.is_none(), "{case}");
            if let Some(least) = least {
                assert!(
                    said.contains(&format!("more items (at least {least})")),
                    "{case}"
                );
                // With so many it can, and with one less it cannot.
                assert_eq!(at(least, 1_000_000_000).verdict, PASS, "{case}");
                assert_eq!(at(least - 1, 1_000_000_000).verdict, OPEN, "{case}");
            } else {
                assert_eq!(at(base, 1_000_000).verdict, PASS, "{case}");
            }
        }
    }
    // No number of items shows it without a margin.
    let got = drift(
        (&all(60, "wilson"), 0),
        &all(60, "wilson"),
        (0.0, 0.95, None),
    );
    assert!(got.reasons[0].ends_with("sample more"), "{:?}", got.reasons);
}

// A bound that is a rounding error outside of 0 to 1 made a share one that
// cannot be compared.
// @req(CP-80)
#[test]
fn a_rounding_error_beside_a_bound_is_no_reason_not_to_compare() {
    for method in ["wilson", TRIALS] {
        for (right, off, compared) in [
            (300, 0.0, true),
            (300, 2.3e-16, true),
            (300, 1e-10, true),
            (0, -1e-18, true),
            (0, -1e-10, true),
            (300, 1e-3, false),
            (0, -1e-3, false),
        ] {
            let exact = share(right, 300, 300, 0.95, method);
            let mut e = exact.clone();
            if right == 0 {
                (e.value, e.lower) = (e.value + off, e.lower + off);
            } else {
                (e.value, e.upper) = (e.value + off, e.upper + off);
            }
            let of = (0.05, 0.95, None);
            let got = drift((&e, 0), &e, of);
            let case = format!("{method} {right} {off}: {got:?}");
            assert_eq!(got.verdict == PASS, compared, "{case}");
            let want = drift((&exact, 0), &exact, of);
            let same = |a: &Check, b: &Check| a.estimate == b.estimate;
            assert_eq!(same(&got, &want), compared, "{case}");
        }
    }
}

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn lines(&self, rel: &str, lines: impl IntoIterator<Item = Value>) -> PathBuf {
        let lines = lines.into_iter().map(|l| format!("{l}\n"));
        std::fs::write(self.path(rel), lines.collect::<String>()).unwrap();
        self.path(rel)
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        let code = o.status.code().unwrap_or(-1);
        (code, String::from_utf8_lossy(&all).into_owned())
    }
}

fn info() -> model::ModelInfo {
    model::ModelInfo {
        name: "m".into(),
        task: "t".into(),
        ..Default::default()
    }
}

/// Different questions, each with the answer `1`.
fn questions(d: &Dir, n: usize) -> model::Dataset {
    let items = (0..n).map(|i| json!({"id": i, "input": format!("question {i}"), "expected": "1"}));
    model::load_dataset(&d.lines("set.jsonl", items)).unwrap()
}

/// The latency and the cost of a run: how many of which lines, each without
/// its id.
fn figures(lines: &[(usize, Value)]) -> (Check, Check) {
    let d = Dir::new();
    let all = lines.iter();
    let each = all.flat_map(|(n, line)| std::iter::repeat_n(line, *n));
    let each = each.enumerate().map(|(i, line)| {
        let mut line = line.clone();
        line["id"] = json!(i);
        line
    });
    let said = model::load_predictions(&d.lines("p.jsonl", each)).unwrap();
    let set = questions(&d, lines.iter().map(|(n, _)| n).sum());
    let r = model::evaluate_model(&info(), &set, &said, &Default::default());
    let of = |id: &str| r.checks.iter().find(|c| c.id == id).unwrap().clone();
    (of("model.latency"), of("model.cost"))
}

/// What a rule about `metric` makes of `c`.
fn ruled(c: &Check, metric: &str, max: f64) -> RuleOutcome {
    let policy = Policy::parse(&format!(
        "[policy]\nname = 'p'\n[[rules]]\nid = 'q'\nchecks = '{}'\nmetric = '{metric}'\nmax = {max}\n",
        c.id
    ))
    .unwrap();
    let mut r = report("x", &share(1, 1, 1, 0.95, "wilson"), 0);
    r.checks = vec![c.clone()];
    evaluate(&policy, &[r])[0].outcome
}

// A request that a rate limit refused at once counted as a fast answer: with 13
// of 100 of them the median fell from 156 ms to 38 ms, and a rule accepted it.
// To leave the failed ones out hid those that ran into their timeout.
// @req(CP-80)
#[test]
fn a_failed_request_makes_no_latency_better() {
    let ok = |ms: f64| json!({"output": "1", "latency_ms": ms, "cost_usd": 0.02});
    let not = |ms: f64, cost: f64| json!({"error": "HTTP 503", "latency_ms": ms, "cost_usd": cost});
    let empty = |output: Value| json!({"output": output, "latency_ms": 1, "cost_usd": 0});
    let wrong = json!({"output": "2", "latency_ms": 1, "cost_usd": 0.02});
    let good = [(50, ok(100.0)), (50, ok(200.0))];
    let with = |more: &[(usize, Value)]| [&good[..], more].concat();
    // The least p50, p95 and cost per request, and the errors.
    for (case, lines, p50, p95, usd, errors) in [
        ("all answered", with(&[]), 150.0, 200.0, 0.02, 0.0),
        (
            "refused at once",
            with(&[(80, not(1.0, 0.0))]),
            150.0,
            200.0,
            0.02,
            80.0,
        ),
        (
            "null at once",
            with(&[(80, empty(json!(null)))]),
            150.0,
            200.0,
            0.02,
            0.0,
        ),
        (
            "empty at once",
            with(&[(80, empty(json!(" ")))]),
            150.0,
            200.0,
            0.02,
            0.0,
        ),
        (
            "timeouts",
            with(&[(10, not(9000.0, 0.5))]),
            200.0,
            9000.0,
            0.06,
            10.0,
        ),
        // Neither all requests nor the answers alone show these.
        (
            "timeouts among refusals",
            with(&[(8, not(9000.0, 0.5)), (300, not(1.0, 0.0))]),
            200.0,
            9000.0,
            0.04,
            308.0,
        ),
    ] {
        let (latency, cost) = figures(&lines);
        let got = |c: &Check, key: &str| c.measurements[key];
        let case = format!("{case}: {latency:?} {cost:?}");
        assert!(got(&latency, "p50_ms") >= p50, "{case}");
        assert!(got(&latency, "p95_ms") >= p95, "{case}");
        assert!(got(&latency, "p99_ms") >= p95, "{case}");
        assert!(got(&cost, "usd_per_request") >= usd - 1e-9, "{case}");
        let n: usize = lines.iter().map(|(n, _)| n).sum();
        for c in [&latency, &cost] {
            assert_eq!(c.verdict, INFO, "{case}");
            assert_eq!(got(c, "answered"), 100.0, "{case}");
            assert_eq!(got(c, "n"), n as f64, "{case}");
            assert_eq!(got(c, "missing"), 0.0, "{case}");
            assert_eq!(got(c, "errors"), errors, "{case}");
            assert_eq!(c.reasons.is_empty(), n == 100, "{case}");
            assert!(
                c.reasons
                    .iter()
                    .all(|r| r.contains("failed or gave no answer"))
            );
            // The way to ask for a run without errors.
            let none = ruled(c, "errors", 0.0) == RuleOutcome::Satisfied;
            assert_eq!(none, errors == 0.0, "{case}");
        }
        assert_eq!(
            ruled(&latency, "p50_ms", 149.0),
            RuleOutcome::Violated,
            "{case}"
        );
    }
    // A wrong answer is one, and as fast as it was.
    let (latency, _) = figures(&with(&[(150, wrong)]));
    assert_eq!(latency.measurements["p50_ms"], 1.0);
    assert!(latency.reasons.is_empty(), "{:?}", latency.reasons);
    // Of failures alone nothing is known.
    let (latency, cost) = figures(&[(40, not(1.0, 0.0))]);
    for (c, metric) in [(latency, "p50_ms"), (cost, "usd_per_request")] {
        assert_eq!(c.verdict, OPEN, "{c:?}");
        assert!(c.reasons[0].contains("none of the 40"), "{c:?}");
        assert_eq!(ruled(&c, metric, 1e9), RuleOutcome::Unresolved);
    }
}

// Of 58 answers at 100 ms, one at 1000 and one at 10000, and 10 errors at 4600,
// p99 was 4690 ms: below that of all 70, which is 6274, so that a rule with
// `max = 5000` accepted what it had refused.
// @req(CP-80)
#[test]
fn no_figure_is_below_that_of_the_answers_or_of_all_requests() {
    let ok = |ms: f64| {
        (
            1,
            json!({"output": "1", "latency_ms": ms, "cost_usd": ms / 1e5}),
        )
    };
    let not = |ms: f64| {
        (
            1,
            json!({"error": "x", "latency_ms": ms, "cost_usd": ms / 1e5}),
        )
    };
    let mut seed = 7u64;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let mut sets = vec![(
        [vec![100.0; 58], vec![1000.0, 10000.0]].concat(),
        vec![4600.0; 10],
    )];
    for _ in 0..150 {
        let mut some = |least: u64| -> Vec<f64> {
            let n = least + random(12);
            // Many are equal, and some far out.
            let one = |_| (1 + random(9)) as f64 * [1.0, 10.0, 1000.0][random(3) as usize];
            (0..n).map(one).collect()
        };
        sets.push((some(1), some(0)));
    }
    for (i, (answers, others)) in sets.iter().enumerate() {
        let lines = answers.iter().map(|x| ok(*x));
        let lines: Vec<_> = lines.chain(others.iter().map(|x| not(*x))).collect();
        let (latency, cost) = figures(&lines);
        let all = [&answers[..], others].concat();
        for (key, q) in [("p50_ms", 0.5), ("p95_ms", 0.95), ("p99_ms", 0.99)] {
            let got = latency.measurements[key];
            for of in [answers, &all] {
                let least = stats::quantile(of, q);
                assert!(got >= least, "{key} {got} {least}: {answers:?} {others:?}");
            }
            if others.is_empty() {
                assert_eq!(got, stats::quantile(answers, q));
            }
        }
        let got = cost.measurements["usd_per_request"] * 1e5;
        for of in [answers, &all] {
            assert!(
                got >= stats::mean(of) - 1e-6,
                "{got}: {answers:?} {others:?}"
            );
        }
        if i == 0 {
            let p99 = ruled(&latency, "p99_ms", 5000.0);
            assert_eq!(p99, RuleOutcome::Violated, "{latency:?}");
        }
    }
}

/// What each evaluation says of a set about its copies: `eval model`, `compare`,
/// `trials` and `dataset`.
fn about_copies(items: &[Value]) -> [Check; 4] {
    let d = Dir::new();
    let path = d.lines("set.jsonl", items.iter().cloned());
    let set = model::load_dataset(&path).unwrap();
    let said = items.iter();
    let said = said.map(|i| json!({"id": i["id"], "output": i["expected"]}));
    let said = model::load_predictions(&d.lines("p.jsonl", said)).unwrap();
    let options = model::CompareOptions {
        max_regression: Some(0.1),
        ..Default::default()
    };
    let two = [said.clone(), said.clone()];
    let set_only = dataset::check_dataset(&path, None, &Default::default());
    [
        model::evaluate_model(&info(), &set, &said, &Default::default()),
        model::compare_models(&info(), &set, &said, &said, "prod", &options),
        model::evaluate_trials(&info(), &set, &two, &Default::default()),
        set_only.unwrap(),
    ]
    .map(|mut r| r.checks.remove(0))
}

// 60 rows with 5 questions gave the interval of 60 items, and nothing that the
// gate shows said so. Neither did it of 60 empty rows.
// @req(CP-80)
#[test]
fn a_set_of_copies_is_named() {
    let of = |n: usize, item: &dyn Fn(usize) -> Value| -> Vec<Value> {
        let items = (0..n).map(|i| {
            let mut item = item(i);
            item["id"] = json!(format!("q{i}"));
            item
        });
        items.collect()
    };
    let ask = |i: usize| {
        format!(
            "what is the capital of country {}",
            (b'a' + i as u8) as char
        )
    };
    let spaced = |i: usize| ask(i % 5).replace(' ', &" ".repeat(1 + i / 5));
    for (case, items, distinct) in [
        (
            "copies",
            of(60, &|i| json!({"input": ask(i % 5), "expected": "y"})),
            5,
        ),
        (
            "empty",
            of(60, &|_| json!({"input": "", "expected": ""})),
            1,
        ),
        (
            "spaces",
            of(60, &|i| json!({"prompt": spaced(i), "expected": "y"})),
            5,
        ),
        (
            "counter",
            of(
                60,
                &|i| json!({"question": format!("{} (#{i})", ask(i % 5)), "expected": 1}),
            ),
            5,
        ),
        (
            "row numbers",
            of(
                60,
                &|i| json!({"input": ask(i % 5), "expected": "y", "row": i, "Created_At": format!("2026-01-01 10:00:{i}"), "hash": format!("ab{i}"), "task_id": format!("t/{i}"), "qid": i}),
            ),
            5,
        ),
        (
            "counted twice",
            of(
                60,
                &|i| json!({"input": format!("{} (#{})", ask(i % 5), i % 30), "expected": 1}),
            ),
            5,
        ),
        (
            "messages",
            of(
                60,
                &|i| json!({"input": [{"role": "user", "content": ask(i % 5)}], "expected": "y"}),
            ),
            5,
        ),
        (
            "a sentence",
            of(60, &|i| json!({"sentence": ask(i % 5), "expected": "y"})),
            5,
        ),
        // More than a twentieth, and not more.
        (
            "four of 60",
            of(
                60,
                &|i| json!({"input": format!("question {}", i % 56), "expected": "y"}),
            ),
            56,
        ),
        (
            "three of 60",
            of(
                60,
                &|i| json!({"input": format!("question {}", i % 57), "expected": "y"}),
            ),
            0,
        ),
        // A name of the list does not count within another field or with more
        // than a plain value, and one that can be data is not on it.
        (
            "row of a table",
            of(
                60,
                &|i| json!({"question": "does it pay?", "row": {"age": i}, "expected": "y"}),
            ),
            0,
        ),
        (
            "id of a user",
            of(
                60,
                &|i| json!({"question": "may it delete?", "user": {"id": i, "role": "guest"}, "expected": "y"}),
            ),
            0,
        ),
        (
            "moment",
            of(
                60,
                &|i| json!({"question": "is it there?", "video": "a.mp4", "timestamp": i * 5, "expected": "y"}),
            ),
            0,
        ),
        (
            "commit",
            of(
                60,
                &|i| json!({"prompt": "is it a bug?", "sha": format!("{i:040x}"), "expected": "y"}),
            ),
            0,
        ),
        (
            "malware",
            of(
                60,
                &|i| json!({"prompt": "is it bad?", "sha256": format!("{i:064x}"), "expected": "y"}),
            ),
            0,
        ),
        (
            "product",
            of(
                60,
                &|i| json!({"question": "is it sold?", "item_id": format!("B{i}"), "expected": "y"}),
            ),
            0,
        ),
        // One field of its own is enough, and so is the end of a question.
        (
            "image",
            of(
                60,
                &|i| json!({"question": "is it a cat?", "image": format!("scan_{i}.png"), "expected": "y"}),
            ),
            0,
        ),
        (
            "image id",
            of(
                60,
                &|i| json!({"question": "is it a cat?", "image_id": i, "expected": "y"}),
            ),
            0,
        ),
        (
            "columns",
            of(
                60,
                &|i| json!({"prompt": "is it fraud?", "amount": i * 7, "age": i % 50, "expected": "y"}),
            ),
            0,
        ),
        (
            "options",
            of(
                60,
                &|i| json!({"question": "which is prime?", "options": [(2 * i).to_string(), (2 * i + 1).to_string()], "expected": "B"}),
            ),
            0,
        ),
        (
            "fields of an option",
            of(
                60,
                &|i| json!({"question": "which?", "options": {"a": (i % 2 == 0).then_some(i / 2), "b": (i % 2 == 1).then_some(i / 2)}, "expected": "B"}),
            ),
            0,
        ),
        (
            "file",
            of(
                60,
                &|i| json!({"input": "does it compile?", "file": format!("case{i}.rs"), "expected": "y"}),
            ),
            0,
        ),
        (
            "molecule",
            of(
                60,
                &|i| json!({"question": "is it toxic?", "smiles": format!("C1CC{i}N"), "expected": "n"}),
            ),
            0,
        ),
        (
            "account",
            of(
                60,
                &|i| json!({"question": "is it valid?", "value": format!("DE{i:020}"), "expected": "y"}),
            ),
            0,
        ),
        (
            "no white space",
            of(
                60,
                &|i| json!({"question": "情感是什么?", "text": format!("电影{i}很好看"), "expected": "正"}),
            ),
            0,
        ),
        (
            "day",
            of(
                60,
                &|i| json!({"question": "is it a holiday?", "date": format!("2026-01-{i}"), "expected": "n"}),
            ),
            0,
        ),
        (
            "a row in the question",
            of(
                60,
                &|i| json!({"input": {"text": "is it even?", "index": i}, "expected": "y"}),
            ),
            0,
        ),
        (
            "number in brackets",
            of(
                60,
                &|i| json!({"input": format!("is it even? ({i})"), "expected": "y"}),
            ),
            0,
        ),
        (
            "number of an issue",
            of(
                60,
                &|i| json!({"input": format!("is it fixed? #{i}"), "expected": "y"}),
            ),
            0,
        ),
        (
            "numbers that do not run on",
            of(
                60,
                &|i| json!({"input": format!("is it fixed? (#{})", i * i), "expected": "y"}),
            ),
            0,
        ),
        // Different, though much is the same.
        (
            "numbers",
            of(
                60,
                &|i| json!({"input": format!("is it even? {i}"), "expected": "y"}),
            ),
            0,
        ),
        (
            "signs",
            of(
                40,
                &|i| json!({"input": format!("{} {} 2", i / 4, ["+", "-", "*", "/"][i % 4]), "expected": "y"}),
            ),
            0,
        ),
        (
            "context",
            of(
                26,
                &|i| json!({"input": "Sum it up", "context": [ask(i)], "expected": "y"}),
            ),
            0,
        ),
        (
            "other answers",
            of(60, &|i| json!({"input": "say it", "expected": i})),
            0,
        ),
        (
            "no text",
            of(60, &|_| json!({"expected": "y", "lang": "en"})),
            0,
        ),
    ] {
        let n = items.len();
        for (i, c) in about_copies(&items).into_iter().enumerate() {
            let case = format!("{case} {i}: {:?}", c.reasons);
            let told: Vec<_> = c
                .reasons
                .iter()
                .filter(|r| r.contains("repeat the text"))
                .collect();
            assert_eq!(told.len(), usize::from(distinct > 0), "{case}");
            if distinct > 0 {
                let want = format!("Limitation: {} of {n} item(s)", n - distinct);
                assert!(told[0].starts_with(&want), "{case}");
                assert!(
                    told[0].contains(&format!("{distinct} are distinct")),
                    "{case}"
                );
                assert_eq!(c.measurements["distinct_items"], distinct as f64, "{case}");
            }
            // The verdict and the interval are of all of them.
            let want = [INFO, if n > 30 { PASS } else { OPEN }, INFO, PASS][i];
            assert_eq!(c.verdict, want, "{case}");
            if let Some(e) = &c.estimate {
                assert_eq!(e.n, n, "{case}");
            }
        }
    }
}

// Where `null` is the right answer, giving it counted as giving none, and
// `eval trials` did not say in which trial answers were missing.
// @req(CP-80)
#[test]
fn null_is_an_answer_where_it_is_expected_and_a_trial_without_answers_is_named() {
    let d = Dir::new();
    let n = 60;
    let expected = |i: usize| if i == 0 { json!(null) } else { json!("1") };
    let items =
        (0..n).map(|i| json!({"id": i, "input": format!("q {i}"), "expected": expected(i)}));
    let set = model::load_dataset(&d.lines("set.jsonl", items)).unwrap();
    let said = |file: &str, at: usize, line: Value| {
        let lines = (0..n).map(|i| {
            let mut l = if i == at {
                line.clone()
            } else {
                json!({"output": expected(i)})
            };
            l["id"] = json!(i);
            l
        });
        model::load_predictions(&d.lines(file, lines)).unwrap()
    };
    let good = said("good.jsonl", n, json!({}));
    let options = model::CompareOptions {
        max_regression: Some(0.2),
        ..Default::default()
    };
    for (case, at, line, missing) in [
        ("null, as expected", 0, json!({"output": null}), 0),
        ("another answer", 0, json!({"output": "1"}), 0),
        ("no output", 0, json!({}), 1),
        ("null for something else", 1, json!({"output": null}), 1),
        (
            "nothing before the cut",
            1,
            json!({"output": "", "finish_reason": "length"}),
            1,
        ),
    ] {
        // For `eval compare` a cut answer is none that is missing.
        let open = missing > 0 && line["finish_reason"].is_null();
        let bad = said("bad.jsonl", at, line);
        for (cand, base) in [(&bad, &good), (&good, &bad)] {
            let r = model::compare_models(&info(), &set, cand, base, "prod", &options);
            let (c, want) = (&r.checks[0], if open { OPEN } else { PASS });
            assert_eq!(c.verdict, want, "{case}: {:?}", c.reasons);
        }
        let trials = [good.clone(), bad];
        let r = model::evaluate_trials(&info(), &set, &trials, &Default::default());
        let c = &r.checks[0];
        let told: Vec<_> = c
            .reasons
            .iter()
            .filter(|r| r.starts_with("trial "))
            .collect();
        assert_eq!(told.len(), missing, "{case}: {:?}", c.reasons);
        for why in told {
            assert!(why.starts_with("trial 2 ("), "{case}: {why}");
            assert!(
                why.contains("bad.jsonl): 1 of 60 item(s) had no"),
                "{case}: {why}"
            );
        }
        assert_eq!(c.verdict, INFO, "{case}");
    }
}

// `audit cosign --previous` looked at the size and the head only, though it said
// that the witness had signed it: whoever gave it a shorter one chose how much
// of the history was compared.
// @req(CP-80)
#[test]
fn a_previous_checkpoint_must_be_of_this_witness() {
    const KEY: &str = "codeproof-ed25519";
    let d = Dir::new();
    for k in ["log", "wit", "new"] {
        let (code, out) = d.run(&["keygen", "--out-dir", k]);
        assert_eq!(code, 0, "{out}");
    }
    let key = |k: &str| d.path(k).join(format!("{KEY}.pem"));
    let log = d.path("a.jsonl");
    let save = |rel: &str, cp: &translog::Checkpoint| {
        std::fs::write(d.path(rel), serde_json::to_string(cp).unwrap()).unwrap();
    };
    translog::append(&log, "policy", br#"{"n":1}"#).unwrap();
    let bare = translog::checkpoint(&log, &key("log")).unwrap();
    let mine = translog::cosign(&log, &bare, &key("wit"), None).unwrap();
    let mut forged = mine.clone();
    forged.witnesses[0].signature_hex = "00".repeat(64);
    save("bare.json", &bare);
    save("mine.json", &mine);
    save("forged.json", &forged);
    translog::append(&log, "policy", br#"{"n":2}"#).unwrap();
    save("cp.json", &translog::checkpoint(&log, &key("log")).unwrap());
    let old = Path::new("wit").join(format!("{KEY}.pub.pem"));
    let old = old.to_str().unwrap();
    // Of two keys in one file, only the first was looked at.
    let pem = |k: &str| std::fs::read_to_string(d.path(k).join(format!("{KEY}.pub.pem"))).unwrap();
    std::fs::write(d.path("both.pem"), pem("log") + &pem("wit")).unwrap();
    for (signer, previous, former, code) in [
        ("wit", Some("mine.json"), None, 0),
        ("wit", None, None, 0),
        ("wit", Some("bare.json"), None, 2),
        ("wit", Some("forged.json"), None, 2),
        ("new", Some("mine.json"), None, 2),
        ("new", Some("mine.json"), Some(old), 0),
        ("new", Some("forged.json"), Some(old), 2),
        ("new", None, Some(old), 2),
        ("new", Some("mine.json"), Some("both.pem"), 2),
    ] {
        let with = key(signer);
        let mut args = vec!["audit", "cosign", "a.jsonl", "--checkpoint", "cp.json"];
        args.extend(["--sign-key", with.to_str().unwrap()]);
        args.extend(previous.iter().flat_map(|p| ["--previous", p]));
        args.extend(former.iter().flat_map(|k| ["--former-key", k]));
        let (got, out) = d.run(&args);
        assert_eq!(got, code, "{args:?}: {out}");
        let refused = out.contains("no valid signature of this witness");
        let both = former == Some("both.pem");
        assert_eq!(refused, code == 2 && previous.is_some() && !both, "{out}");
        assert_eq!(out.contains("one public key"), both, "{out}");
    }
}
