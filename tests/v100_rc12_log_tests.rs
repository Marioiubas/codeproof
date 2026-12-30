//! v1.0.0-rc.12: a baseline that failed does not make a candidate look good,
//! a report says what was sent to the model, and what was given to be checked
//! is checked (CP-79, area B of the 1.0.0-rc.11 audit). Every refusal is
//! beside a control.

use codeproof::accept::eval::{judge, model, serving};
use codeproof::accept::evidence::{AcceptanceReport, Check, CheckVerdict, EvidenceKind};
use codeproof::accept::policy::{Policy, RuleOutcome, evaluate};
use codeproof::accept::{attest, monitor, pack, stats, translog};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

const KEY: &str = "codeproof-ed25519";

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }

    /// Runs the program with a `~/.curlrc` that would show if it were read.
    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
        self.write("home/.curlrc", "header = \"X-From-Curlrc: 1\"\n");
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["--color", "never"])
            .args(args)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .env_remove("http_proxy")
            .env_remove("https_proxy")
            .env_remove("HTTPS_PROXY")
            .env_remove("all_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("no_proxy")
            .env_remove("NO_PROXY")
            .envs(["HOME", "CURL_HOME", "USERPROFILE"].map(|k| (k, self.path("home"))))
            .envs(env.iter().copied())
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let all = [o.stdout, o.stderr].concat();
        let code = o.status.code().unwrap_or(-1);
        (code, String::from_utf8_lossy(&all).into_owned())
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.run_with(args, &[])
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}");
        out
    }
}

/// Answers of two models: how many items, the candidate's, the baseline's.
/// `r` is right, `w` wrong, `e` an error, `-` no line at all, `n` null; `c` is
/// wrong and cut off, `l` and `f` are empty and cut off by the length limit and
/// by a filter, and `0` is empty.
type Answers = &'static [(usize, char, char)];

fn info() -> model::ModelInfo {
    model::ModelInfo {
        name: "m".into(),
        task: "t".into(),
        ..Default::default()
    }
}

/// The data set (each fifth item in the language `it`) and what the two said.
fn files(d: &Dir, answers: Answers) -> (model::Dataset, model::Predictions, model::Predictions) {
    let (mut set, mut cand, mut base) = (String::new(), String::new(), String::new());
    let all = answers.iter();
    let each = all.flat_map(|(n, c, b)| std::iter::repeat_n((*c, *b), *n));
    for (i, (c, b)) in each.enumerate() {
        let lang = if i % 5 == 0 { "it" } else { "en" };
        let item = json!({"id": i, "input": format!("q {i}"), "expected": "1", "lang": lang});
        set += &format!("{item}\n");
        for (file, said) in [(&mut cand, c), (&mut base, b)] {
            let line = match said {
                'r' => json!({"id": i, "output": "1"}),
                'w' => json!({"id": i, "output": "x"}),
                'e' => json!({"id": i, "error": "HTTP 429"}),
                'n' => json!({"id": i, "output": null}),
                'c' => json!({"id": i, "output": "x", "finish_reason": "length"}),
                'l' => json!({"id": i, "output": "", "finish_reason": "length"}),
                'f' => json!({"id": i, "output": " ", "finish_reason": "content_filter"}),
                '0' => json!({"id": i, "output": "", "finish_reason": "stop"}),
                _ => continue,
            };
            *file += &format!("{line}\n");
        }
    }
    d.write("d.jsonl", set)
        .write("c.jsonl", cand)
        .write("b.jsonl", base);
    let of = |rel: &str| model::load_predictions(&d.path(rel)).unwrap();
    let set = model::load_dataset(&d.path("d.jsonl")).unwrap();
    (set, of("c.jsonl"), of("b.jsonl"))
}

fn compared(answers: Answers, options: &model::CompareOptions) -> AcceptanceReport {
    let (set, cand, base) = files(&Dir::new(), answers);
    model::compare_models(&info(), &set, &cand, &base, "prod", options)
}

fn margin(drop: f64) -> model::CompareOptions {
    model::CompareOptions {
        max_regression: Some(drop),
        ..Default::default()
    }
}

const PASS: CheckVerdict = CheckVerdict::Pass;
const FAIL: CheckVerdict = CheckVerdict::Fail;
const OPEN: CheckVerdict = CheckVerdict::Inconclusive;

// An error of the baseline counted as its wrong answer, so a candidate that
// loses 50 of the 920 items that both answered passed as 0.030 better when
// the baseline had run into a rate limit 80 times.
// @req(CP-79)
#[test]
fn an_error_of_the_baseline_does_not_speak_for_the_candidate() {
    let cases: &[(Answers, f64, CheckVerdict, &str)] = &[
        (
            &[(80, 'r', 'e'), (50, 'w', 'r'), (870, 'r', 'r')],
            0.02,
            OPEN,
            "80 of 1000",
        ),
        (
            &[(50, 'r', 'e'), (25, 'w', 'r'), (325, 'r', 'r')],
            0.02,
            OPEN,
            "50 of 400",
        ),
        // The same candidates beside a baseline that answered.
        (
            &[(80, 'r', 'r'), (50, 'w', 'r'), (870, 'r', 'r')],
            0.02,
            FAIL,
            "",
        ),
        (
            &[(50, 'r', 'r'), (25, 'w', 'r'), (325, 'r', 'r')],
            0.02,
            FAIL,
            "",
        ),
        // The candidate is wrong where nobody knows what the baseline says.
        (&[(50, 'w', 'e'), (950, 'r', 'r')], 0.02, OPEN, "50 of 1000"),
        // An outage that both had: errors of the candidate stay failures.
        (&[(50, 'e', 'e'), (950, 'r', 'r')], 0.02, OPEN, "50 of 1000"),
        (&[(50, 'e', 'r'), (950, 'r', 'r')], 0.02, FAIL, ""),
        // Not enough to matter: right whatever the baseline would have said,
        // and lost whatever it would have said.
        (&[(80, 'r', 'e'), (920, 'r', 'r')], 0.02, PASS, "80 of 1000"),
        (&[(5, 'w', 'e'), (995, 'r', 'r')], 0.02, PASS, "5 of 1000"),
        (&[(50, 'e', 'e'), (950, 'r', 'r')], 0.1, PASS, "50 of 1000"),
        (
            &[(5, 'r', 'e'), (200, 'w', 'r'), (795, 'r', 'r')],
            0.02,
            FAIL,
            "5 of 1000",
        ),
        // Better on what both answered.
        (
            &[(50, 'r', 'e'), (100, 'r', 'w'), (850, 'r', 'r')],
            0.0,
            PASS,
            "50 of 1000",
        ),
        // Not covered at all stays inconclusive.
        (&[(1, 'r', '-'), (999, 'r', 'r')], 0.02, OPEN, ""),
    ];
    for (answers, drop, want, count) in cases {
        let r = compared(answers, &margin(*drop));
        let c = &r.checks[0];
        assert_eq!(c.verdict, *want, "{answers:?}: {:?}", c.reasons);
        // The first reason is what the terminal shows.
        let said = c.reasons[0].contains("the baseline did not answer");
        assert_eq!(said, !count.is_empty(), "{answers:?}: {:?}", c.reasons);
        assert!(c.reasons[0].contains(count), "{answers:?}: {:?}", c.reasons);
        let again = c.reasons[0].contains("Run it again");
        assert_eq!(again, said && *want == OPEN, "{answers:?}: {:?}", c.reasons);
        let e = c.estimate.as_ref().unwrap();
        assert!(e.defects().is_empty() && e.lower <= e.value && e.value <= e.upper);
    }
    // The difference is over all items, and one without an answer of the
    // baseline counts for neither side in it.
    let r = compared(cases[0].0, &margin(0.02));
    let e = r.checks[0].estimate.clone().unwrap();
    assert_eq!((e.value, e.n), (-0.05, 1000), "{e:?}");
    let m = &r.checks[0].measurements;
    assert_eq!(
        (m["baseline_only_correct"], m["candidate_only_correct"]),
        (50.0, 0.0)
    );

    // Without a margin the policy decides, and it reads the interval. So it
    // does where the wider one is asked for.
    let policy = Policy::parse("[policy]\nname = 'p'\n[[rules]]\nid = 'q'\nchecks = 'model.regression.*'\nmetric = 'delta_exact_match'\nmin = -0.02\n").unwrap();
    for (answers, outcome) in [
        (cases[0].0, RuleOutcome::Unresolved),
        (cases[2].0, RuleOutcome::Violated),
        (cases[7].0, RuleOutcome::Satisfied),
    ] {
        for min_discordant in [0, 1000] {
            let options = model::CompareOptions {
                min_discordant,
                ..Default::default()
            };
            let r = compared(answers, &options);
            assert_eq!(r.checks[0].verdict, CheckVerdict::Info);
            let got = evaluate(&policy, &[r])[0].outcome;
            assert_eq!(got, outcome, "{answers:?} {min_discordant}");
        }
    }
}

// The rule itself: whatever the baseline would have said on the items that it
// did not answer, a pass and a fail would be the same.
// @req(CP-79)
#[test]
fn a_verdict_holds_whatever_the_baseline_would_have_said() {
    let cases: &[(Answers, f64)] = &[
        (
            &[(6, 'r', 'e'), (2, 'w', 'e'), (1, 'w', 'r'), (191, 'r', 'r')],
            0.06,
        ),
        (
            &[(9, 'r', 'e'), (3, 'e', 'e'), (3, 'r', 'w'), (105, 'w', 'w')],
            0.1,
        ),
        (
            &[
                (4, 'r', 'e'),
                (4, 'w', 'e'),
                (40, 'w', 'r'),
                (102, 'r', 'r'),
            ],
            0.1,
        ),
        (
            &[(7, 'r', 'e'), (7, 'w', 'e'), (6, 'w', 'r'), (130, 'r', 'r')],
            0.05,
        ),
    ];
    let mut decided = 0;
    for (answers, drop) in cases {
        let count = |c: fn(char) -> bool, b: char| -> usize {
            let of = answers.iter().filter(|(_, x, y)| c(*x) && *y == b);
            of.map(|(n, _, _)| n).sum()
        };
        let right: fn(char) -> bool = |c| c == 'r';
        let not: fn(char) -> bool = |c| c != 'r';
        let n: usize = answers.iter().map(|(n, _, _)| n).sum();
        let verdict = compared(answers, &margin(*drop)).checks[0].verdict;
        decided += usize::from(verdict != OPEN);
        let mut seen = std::collections::BTreeSet::new();
        for losses in 0..=count(not, 'e') {
            for wins in 0..=count(right, 'e') {
                let (b, c) = (count(not, 'r') + losses, count(right, 'w') + wins);
                let (_, lo, hi) = stats::paired_difference_interval(b, c, n, 0.95);
                let would = match (lo >= -drop, hi < -drop) {
                    (true, _) => PASS,
                    (_, true) => FAIL,
                    _ => OPEN,
                };
                assert!(verdict == OPEN || verdict == would, "{answers:?} {b} {c}");
                seen.insert(would.label());
            }
        }
        // What is left open does depend on it, or is open anyway.
        assert!(verdict != OPEN || seen.len() > 1 || seen.contains(OPEN.label()));
    }
    assert_eq!(decided, 3, "the cases decide something");
}

// A run without errors says what rc.11 said (its output is recorded here).
// @req(CP-79)
#[test]
fn a_comparison_without_errors_is_as_before() {
    let answers: Answers = &[
        (12, 'w', 'r'),
        (7, 'r', 'w'),
        (3, 'w', 'w'),
        (378, 'r', 'r'),
    ];
    let r = compared(answers, &margin(0.05));
    let mut check = serde_json::to_value(&r.checks[0]).unwrap();
    let recorded = include_str!("data/rc12_log/compare.json");
    let mut recorded: Value = serde_json::from_str(recorded).unwrap();
    // The digest is of how the file here is written, and the last digits of a
    // bound are of the machine.
    for c in [&mut check, &mut recorded] {
        c.as_object_mut().unwrap().remove("attributes");
        let e = c["estimate"].as_object_mut().unwrap();
        e.remove("dataset_digest");
        for bound in ["lower", "upper"] {
            e[bound] = json!(format!("{:.9}", e[bound].as_f64().unwrap()));
        }
        let p = c["measurements"]["mcnemar_p"].as_f64().unwrap();
        c["measurements"]["mcnemar_p"] = json!(format!("{p:.9}"));
    }
    assert_eq!(check, recorded);
}

fn evaluated(answers: Answers, slices: bool) -> [AcceptanceReport; 2] {
    let (set, cand, base) = files(&Dir::new(), answers);
    let options = model::ModelEvalOptions::default();
    [base, cand].map(|p| {
        let mut r = model::evaluate_model(&info(), &set, &p, &options);
        if slices {
            let by = model::SliceOptions {
                fields: vec!["lang".into()],
                min_slice_n: 1,
            };
            let more = model::slice_checks(&info(), &set, &p, &options, &by);
            r.checks.extend(more);
        }
        r
    })
}

fn drift(base: &AcceptanceReport, current: &AcceptanceReport, drop: f64) -> AcceptanceReport {
    let options = monitor::MonitorOptions {
        max_drop: drop,
        ..Default::default()
    };
    monitor::monitor(base, current, "b", "c", &options).report
}

const UNKNOWN: &str = "does not say how many requests failed";

// `monitor` had the same from the other side: the release evaluation that ran
// into a rate limit is the easier one to keep up with.
// @req(CP-79)
#[test]
fn errors_in_the_baseline_report_do_not_hide_a_drop() {
    // The baseline is the second answer.
    let cases: &[(Answers, CheckVerdict)] = &[
        (&[(800, 'r', 'e'), (600, 'w', 'r'), (8600, 'r', 'r')], OPEN),
        (&[(800, 'r', 'r'), (600, 'w', 'r'), (8600, 'r', 'r')], FAIL),
        (&[(10, 'r', 'e'), (9990, 'r', 'r')], PASS),
        (&[(10, 'r', 'e'), (2000, 'w', 'r'), (7990, 'r', 'r')], FAIL),
        // Errors now are failures now.
        (&[(600, 'e', 'r'), (9400, 'r', 'r')], FAIL),
        (&[(10000, 'r', 'r')], PASS),
    ];
    for (answers, want) in cases {
        let [base, current] = evaluated(answers, true);
        let r = drift(&base, &current, 0.02);
        assert!(r.checks.len() >= 4, "the score and its slices");
        for c in &r.checks {
            assert_eq!(c.verdict, *want, "{answers:?} {}: {:?}", c.id, c.reasons);
            let failed = answers.iter().any(|(_, _, b)| *b == 'e');
            let said = c.reasons[0].contains("the baseline has no answer for");
            assert_eq!(said, failed, "{}: {:?}", c.id, c.reasons);
            let again = c.reasons[0].contains("make the baseline report again");
            assert_eq!(again, *want == OPEN, "{}: {:?}", c.id, c.reasons);
        }
        assert!(!r.limitations.join("\n").contains(UNKNOWN), "{answers:?}");
    }

    // Over several trials, whose interval is of another kind.
    let of = |answers: Answers| {
        let (set, _, base) = files(&Dir::new(), answers);
        let trials = [base.clone(), base];
        let options = model::TrialOptions::default();
        model::evaluate_trials(&info(), &set, &trials, &options)
    };
    let current = of(&[(60, ' ', 'w'), (940, ' ', 'r')]);
    let over_trials: &[(Answers, CheckVerdict)] = &[
        (&[(80, ' ', 'e'), (920, ' ', 'r')], OPEN),
        (&[(80, ' ', 'r'), (920, ' ', 'r')], FAIL),
        (&[(80, ' ', 'w'), (920, ' ', 'r')], PASS),
    ];
    for (answers, want) in over_trials {
        let r = drift(&of(answers), &current, 0.02);
        assert_eq!(
            r.checks[0].verdict, *want,
            "{answers:?}: {:?}",
            r.checks[0].reasons
        );
    }

    // A report that does not say is compared as before, and named. One of an
    // earlier release has the errors of the whole, and of no slice: each may
    // have them all, but for its right answers.
    for (answers, silent, errors, named, want) in [
        (cases[0].0, "", None, true, PASS),
        (cases[0].0, ".slice", None, false, OPEN),
        (cases[5].0, ".slice", None, false, PASS),
        (cases[5].0, ".slice", Some(800.0), false, PASS),
        (cases[5].0, "", None, true, PASS),
    ] {
        let [mut base, current] = evaluated(answers, true);
        let older = |c: &&mut Check| c.id.contains(silent) || c.id.contains("worst");
        base.checks.iter_mut().filter(older).for_each(|c| {
            c.measurements.remove("errors");
        });
        if let Some(errors) = errors {
            base.checks[0].measurements.insert("errors".into(), errors);
        }
        let r = drift(&base, &current, 0.02);
        let limits = r.limitations.join("\n");
        assert_eq!(limits.contains(UNKNOWN), named, "{silent:?}: {limits}");
        let slice = r.checks.iter().find(|c| c.id.contains("slice.lang.en"));
        let (verdict, why) = (slice.unwrap().verdict, &slice.unwrap().reasons[0]);
        assert_eq!(verdict, want, "{silent:?}: {why}");
        assert_eq!(
            why.contains("no answer for up to 640 of 8000"),
            want == OPEN
        );
    }
}

// An empty answer that a limit or a filter cut off is no wrong answer of the
// baseline either: as one, 80 of them hid the loss of 50 (rc.12 review). A
// candidate has only itself to blame for its own.
// @req(CP-79)
#[test]
fn an_empty_answer_of_the_baseline_that_was_cut_off_is_none() {
    let cases: &[(Answers, CheckVerdict, &str)] = &[
        (
            &[(80, 'r', 'l'), (50, 'w', 'r'), (870, 'r', 'r')],
            OPEN,
            "80 of 1000 item(s) (80 of",
        ),
        (
            &[(80, 'r', 'f'), (50, 'w', 'r'), (870, 'r', 'r')],
            OPEN,
            "80 of 1000 item(s) (80 of",
        ),
        (
            &[
                (40, 'r', 'e'),
                (40, 'r', 'l'),
                (50, 'w', 'r'),
                (870, 'r', 'r'),
            ],
            OPEN,
            "80 of 1000 item(s) (40 of",
        ),
        (
            &[(80, 'r', 'l'), (920, 'r', 'r')],
            PASS,
            "80 of 1000 item(s) (80 of",
        ),
        // An answer, cut off or not, and an empty one that nothing explains.
        (&[(80, 'r', 'c'), (50, 'w', 'r'), (870, 'r', 'r')], PASS, ""),
        (&[(80, 'r', 'w'), (50, 'w', 'r'), (870, 'r', 'r')], PASS, ""),
        (&[(80, 'r', '0'), (50, 'w', 'r'), (870, 'r', 'r')], PASS, ""),
        // As missing as no line at all.
        (&[(80, 'r', 'n'), (50, 'w', 'r'), (870, 'r', 'r')], OPEN, ""),
        // Of the candidate.
        (&[(80, 'l', 'r'), (920, 'r', 'r')], FAIL, ""),
        (&[(80, 'f', 'r'), (920, 'r', 'r')], FAIL, ""),
    ];
    for (answers, want, said) in cases {
        let base: String = answers.iter().map(|(_, _, b)| *b).collect();
        let r = compared(answers, &margin(0.02));
        let c = &r.checks[0];
        assert_eq!(c.verdict, *want, "{answers:?}: {:?}", c.reasons);
        let none = c.reasons[0].contains("the baseline did not answer");
        assert_eq!(none, !said.is_empty(), "{answers:?}: {:?}", c.reasons);
        assert!(c.reasons[0].contains(said), "{answers:?}: {:?}", c.reasons);
        let e = c.reasons[0].contains("80 answer(s) of the baseline are empty");
        let warned = c.reasons.iter().any(|r| {
            r.starts_with("Limitation: 80 answer(s) of the baseline are empty, nothing says why")
        });
        assert_eq!(
            (e, warned),
            (base.contains('0'), base.contains('0')),
            "{:?}",
            c.reasons
        );
        let scored = c
            .reasons
            .join("\n")
            .contains("are taken either way, the others");
        assert_eq!(scored, base.contains(['l', 'f']), "{:?}", c.reasons);

        // And from the reports, over one trial, its slices and several trials.
        let [base_report, current] = evaluated(answers, true);
        // Independent samples: a loss of 50 in 1000 is only just one of 0.02.
        let one = drift(&base_report, &current, 0.02);
        let (set, cand, base_file) = files(&Dir::new(), answers);
        let several = |p: &model::Predictions| {
            let trials = [p.clone(), p.clone()];
            model::evaluate_trials(&info(), &set, &trials, &model::TrialOptions::default())
        };
        let trials = drift(&several(&base_file), &several(&cand), 0.02);
        for c in one.checks.iter().chain(&trials.checks) {
            let either_way = base.contains(['e', 'l', 'f', 'n']);
            let why = c.reasons.join("\n");
            let said = why.contains("the baseline has no answer for");
            assert_eq!(said, either_way, "{answers:?} {}: {why}", c.id);
            if either_way && answers.len() > 2 {
                assert_eq!(c.verdict, OPEN, "{answers:?} {}: {why}", c.id);
            }
        }
        for r in [&one, &trials] {
            let why = r.checks[0].reasons.join("\n");
            let cut = why.contains("of the baseline were cut off");
            assert_eq!(cut, base.contains(['l', 'f', 'c']), "{answers:?}: {why}");
            let empty = why.contains("of the baseline are empty");
            assert_eq!(empty, base.contains('0'), "{answers:?}: {why}");
            // What the terminal shows.
            let limits = r.limitations.join("\n");
            let shown = limits.contains("the baseline has answers that were cut off or are empty");
            assert_eq!(shown, cut || empty, "{answers:?}: {limits}");
        }
    }
}

// One more win can lower the lower bound at a level like 99.9%: with the
// error of the baseline taken as right, 47 items passed; had it been wrong,
// they would not have (rc.12 review).
// @req(CP-79)
#[test]
fn the_bounds_are_the_outermost_of_all_that_could_have_been() {
    let strict = |confidence: f64| model::CompareOptions {
        confidence,
        ..margin(0.15)
    };
    let cases: &[(Answers, f64, CheckVerdict)] = &[
        (&[(1, 'r', 'e'), (46, 'r', 'r')], 0.999, OPEN),
        (&[(1, 'r', 'w'), (46, 'r', 'r')], 0.999, OPEN),
        (&[(47, 'r', 'r')], 0.999, PASS),
        (&[(1, 'r', 'e'), (46, 'r', 'r')], 0.99, PASS),
    ];
    for (answers, confidence, want) in cases {
        let c = &compared(answers, &strict(*confidence)).checks[0];
        assert_eq!(
            c.verdict, *want,
            "{answers:?} {confidence}: {:?}",
            c.reasons
        );
    }
    let mut lowered = 0;
    for confidence in [0.8, 0.95, 0.999, 0.9999] {
        for n in [34, 47, 90] {
            for (b, or_b) in [(0, 0), (0, 2), (3, 1)] {
                for (c, or_c) in [(0, 0), (0, 6), (2, 9)] {
                    let of = |b, c| stats::paired_difference_interval(b, c, n, confidence);
                    let all = (b..=b + or_b).flat_map(|b| (c..=c + or_c).map(move |c| (b, c)));
                    let all: Vec<_> = all.map(|(b, c)| of(b, c)).collect();
                    let least = all.iter().map(|x| x.1).fold(1.0, f64::min);
                    let most = all.iter().map(|x| x.2).fold(-1.0, f64::max);
                    let (lo, hi) =
                        stats::paired_difference_bounds((b, or_b), (c, or_c), n, confidence);
                    let near = (lo - least).abs() < 1e-8 && (hi - most).abs() < 1e-8;
                    assert!(
                        near,
                        "{confidence} {n} {b}+{or_b} {c}+{or_c}: {lo} {least} {hi} {most}"
                    );
                    lowered += usize::from(least < of(b + or_b, c).1 - 1e-8);
                }
            }
        }
    }
    assert!(lowered > 0, "some of these need the search");
}

// The labels of a judge are no requests, but `monitor` warned that nobody
// knows how many of them failed.
// @req(CP-79)
#[test]
fn a_judge_has_no_failed_requests() {
    let report = |kind| {
        let [mut r, _] = evaluated(&[(100, 'r', 'r')], false);
        r.checks[0].kind = kind;
        r.checks[0].measurements.remove("errors");
        r
    };
    for (kind, warned) in [
        (EvidenceKind::Judgment, false),
        (EvidenceKind::Statistical, true),
    ] {
        let r = report(kind);
        let r = drift(&r, &r, 0.2);
        assert_eq!(r.checks[0].verdict, PASS);
        assert_eq!(
            r.limitations.join("\n").contains(UNKNOWN),
            warned,
            "{kind:?}"
        );
    }
}

// `fetching https://user:password@host/… failed` was printed, in a log of CI
// for example.
// @req(CP-79)
#[test]
fn a_message_does_not_show_who_is_named_in_a_url() {
    // Nobody listens on this port.
    for (location, shown) in [
        (
            "https://bob:open-sesame@127.0.0.1:9/i.json",
            "https://***@127.0.0.1:9/i.json",
        ),
        (
            "https://open-sesame@127.0.0.1:9/i.json",
            "https://***@127.0.0.1:9/i.json",
        ),
        (
            "https://bob:p@open-sesame@127.0.0.1:9/i",
            "https://***@127.0.0.1:9/i",
        ),
        // The user is the host then, so nothing is asked of the right one.
        ("https://127.0.0.1:open/sesame@h/i", "https://***@h/i"),
        (
            "https://bob:open-sesame@[::1/i.json",
            "https://***@[::1/i.json",
        ),
        ("http://bob:open-sesame@h/i.json", "http://***@h/i.json"),
        (
            "https://127.0.0.1:9/@open/i.json",
            "https://127.0.0.1:9/@open/i.json",
        ),
        (
            "https://[::1]:9/@open/i.json",
            "https://[::1]:9/@open/i.json",
        ),
        ("none/bob@open", "none/bob@open"),
    ] {
        let said = format!("{:#}", pack::load_index(location).unwrap_err());
        assert!(said.contains(shown), "{location}: {said}");
        assert!(!said.contains("sesame") && !said.contains("bob:"), "{said}");
    }
    for (url, refused) in [
        ("https://bob:open-sesame@h/v1", true),
        ("https://bob:open/sesame@h/v1", true),
        ("https://h:1/v1/@m", false),
    ] {
        let got = serving::chat_url(url);
        assert_eq!(got.is_err(), refused, "{url}");
        let said = got.map_or_else(|e| format!("{e:#}"), |_| String::new());
        assert!(!said.contains("sesame"), "{said}");
    }
}

// A judge that gave no label for the hard items was compared on the others,
// and nothing said so.
// @req(CP-79)
#[test]
fn items_that_a_judge_left_out_are_counted() {
    let label = |i: usize, label: &str| judge::Label {
        id: i.to_string(),
        label: label.into(),
        reviewer: Some("r".into()),
    };
    let of = |i: usize| label(i, if i.is_multiple_of(2) { "pass" } else { "fail" });
    let humans: Vec<_> = (0..60).map(of).collect();
    for (judged, said) in [(60, false), (50, true)] {
        let labels: Vec<_> = (0..judged).map(of).collect();
        let config = judge::JudgeConfig {
            name: "j".into(),
            model: None,
            rubric_sha256: None,
            prompt_sha256: None,
            pass_label: "pass".into(),
            min_agreement: Some(0.6),
            min_calibration_n: None,
            confidence: None,
            human_labels_signed_by: None,
        };
        let r = judge::calibrate("s", &config, &labels, "a", &humans, "b").unwrap();
        let c = &r.report.checks[0];
        assert_eq!(c.verdict, PASS, "{:?}", c.reasons);
        let reasons = c.reasons.join("\n");
        assert_eq!(
            reasons.contains("10 item(s) that people labelled"),
            said,
            "{reasons}"
        );
    }
}

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// A model server for `n` requests: it answers `1`, or as the question says.
fn server(n: usize) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().take(n) {
            let mut stream = conn.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
                head += &line;
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            let asked = body["messages"].as_array().unwrap().last().unwrap()["content"].clone();
            log.lock().unwrap().push((head, body));
            let (content, ended) = match asked.as_str().unwrap() {
                "long" => (json!("1 and"), "length"),
                "filtered" => (json!(""), "content_filter"),
                "none" => (Value::Null, "content_filter"),
                _ => (json!("1"), "stop"),
            };
            let answer = json!({"model": "tiny", "choices": [{"message": {"content": content}, "finish_reason": ended}]}).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    (url, seen)
}

const EVAL: &[&str] = &[
    "eval",
    "model",
    "--model",
    "tiny",
    "--task",
    "t",
    "--dataset",
    "d.jsonl",
    "--output",
    "r.json",
];
const PROMPT: &str = "The answer is always 1. Say nothing else.";

// A system prompt that held the answers passed a strict gate without a trace:
// the report said "with temperature and seed as recorded" and recorded
// neither. The same calls read the user's own `~/.curlrc`, sent the key of a
// server on this machine to the proxy, broke on a key with a line end after
// it, and scored an answer that was cut off like any other.
// @req(CP-79)
#[test]
fn a_report_says_what_was_sent_to_the_model() {
    let d = Dir::new();
    let ask = |questions: &[&str]| {
        let line = |(i, q): (usize, &&str)| json!({"id": i, "input": q, "expected": "1"});
        let all = questions.iter().enumerate().map(line);
        d.write("d.jsonl", all.map(|l| format!("{l}\n")).collect::<String>());
    };
    // Whatever is asked of a proxy fails.
    let dead = "http://127.0.0.1:9";
    let env = [
        ("TINY_KEY", "test-key-1\r\n"),
        ("http_proxy", dead),
        ("HTTPS_PROXY", dead),
        ("ALL_PROXY", dead),
        ("NO_PROXY", ""),
    ];
    let policy = "[policy]\nschema_version = \"2\"\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"model.exact_match\"\nmetric = \"exact_match\"\nmin = 0.1\n";
    d.write("p.toml", policy);
    let gate = || d.run(&["gate", "--policy", "p.toml", "--report", "r.json"]);

    ask(&["q", "long", "filtered", "none", "q"]);
    let (url, seen) = server(5);
    let more = [
        "--endpoint",
        &url,
        "--endpoint-model",
        "tiny",
        "--api-key-env",
        "TINY_KEY",
        "--system",
        PROMPT,
        "--temperature",
        "1.7",
        "--sampling-seed",
        "11",
        "--max-tokens",
        "5",
    ];
    let (_, out) = d.run_with(&[EVAL, &more[..]].concat(), &env);
    let raw = d.text("r.json");
    assert!(
        !raw.contains("always 1") && !raw.contains("test-key"),
        "{raw}"
    );
    let r: Value = serde_json::from_str(&raw).unwrap();
    let digest = "sha256:b81a156053822212";
    for c in r["checks"].as_array().unwrap() {
        let a = &c["attributes"];
        for (key, want) in [
            ("temperature", "1.7"),
            ("sampling_seed", "11"),
            ("max_tokens", "5"),
            ("system_prompt", "sent"),
            ("system_prompt_bytes", "41"),
        ] {
            assert_eq!(a[key], want, "{key} {c}: {out}");
        }
        let said = a["system_prompt_sha256"].as_str().unwrap();
        assert!(said.starts_with(digest), "{said}");
    }
    let limits = r["limitations"].to_string();
    for said in [
        "temperature 1.7, seed 11, token limit 5",
        digest,
        "as recorded",
    ] {
        assert!(limits.contains(said), "{said}: {limits}");
    }
    assert_eq!(r["checks"][0]["measurements"]["cut_off"], 2.0);
    assert_eq!(r["checks"][0]["measurements"]["errors"], 1.0);
    let why = r["checks"][0]["reasons"].to_string();
    assert!(
        why.contains("1 by the length limit, 1 by a content filter"),
        "{why}"
    );
    assert!(
        d.text("tiny.predictions.jsonl")
            .contains("(finish_reason \\\"content_filter\\\")")
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 5, "no request went to the proxy: {out}");
    for (head, body) in seen.iter() {
        assert!(
            head.contains("Authorization: Bearer test-key-1\r\n"),
            "{head}"
        );
        assert!(!head.contains("Curlrc"), "{head}");
        assert_eq!(body["messages"][0]["content"], PROMPT);
    }
    // The gate decides as before, and says it.
    let (code, out) = gate();
    assert!(code == 0 && out.contains("ACCEPT"), "{out}");
    assert!(
        out.contains("warning: model.exact_match: every request had the system prompt sha256:")
    );
    assert!(out.contains("2 answer(s) were cut off"), "{out}");

    // The statement about the run has the seed, beside those that are given.
    for (given, want) in [
        (vec![], json!(["11"])),
        (vec!["11", "12"], json!(["11", "12"])),
    ] {
        let inputs = attest::EvalRunInputs {
            seeds: given.into_iter().map(str::to_string).collect(),
            ..Default::default()
        };
        let s = attest::eval_run_statement(&d.path("r.json"), &inputs).unwrap();
        assert_eq!(s["predicate"]["seeds"], want);
    }

    // What was not sent is said to be not sent, and is no warning.
    ask(&["q", "q"]);
    let (url, _) = server(2);
    let more = ["--endpoint", &url, "--endpoint-model", "tiny"];
    d.run_with(&[EVAL, &more[..]].concat(), &env);
    let r: Value = serde_json::from_str(&d.text("r.json")).unwrap();
    let a = &r["checks"][0]["attributes"];
    for (key, want) in [
        ("temperature", "0"),
        ("sampling_seed", "not sent"),
        ("max_tokens", "not sent"),
        ("system_prompt", "not sent"),
    ] {
        assert_eq!(a[key], want, "{key}: {a}");
    }
    assert!(a.get("system_prompt_sha256").is_none(), "{a}");
    let (_, out) = gate();
    assert!(
        !out.contains("system prompt") && !out.contains("cut off"),
        "{out}"
    );
    let s = attest::eval_run_statement(&d.path("r.json"), &Default::default()).unwrap();
    assert_eq!(s["predicate"]["seeds"], json!([]));

    // A command asks what it likes, and the report says that it was one.
    let run = "cp tiny.predictions.jsonl \"$CODEPROOF_PREDICTIONS.x\" && mv \"$CODEPROOF_PREDICTIONS.x\" \"$CODEPROOF_PREDICTIONS\"";
    std::fs::rename(d.path("tiny.predictions.jsonl"), d.path("p.jsonl")).unwrap();
    let run = run.replace("tiny.predictions.jsonl", "p.jsonl");
    for (args, by_runner) in [
        (["--runner", &run], true),
        (["--predictions", "p.jsonl"], false),
    ] {
        let (_, out) = d.run(&[EVAL, &args[..]].concat());
        let r: Value = serde_json::from_str(&d.text("r.json")).unwrap();
        let limits = r["limitations"].to_string();
        assert_eq!(limits.contains("--runner"), by_runner, "{limits} {out}");
        let from = r["checks"][0]["attributes"].get("predictions_from");
        assert_eq!(from.is_some(), by_runner, "{r}");
    }
}

// The limit that cut the baseline's answers off made the candidate better.
// They are answers, and stay wrong ones; but both sides are named.
// @req(CP-79)
#[test]
fn an_answer_that_was_cut_off_is_named_in_a_comparison() {
    let d = Dir::new();
    let (set, cand, mut base) = files(&d, &[(100, 'r', 'r')]);
    let options = margin(0.1);
    let run = |base: &model::Predictions| {
        let r = model::compare_models(&info(), &set, &cand, base, "prod", &options);
        (r.checks[0].verdict, r.checks[0].reasons.join("\n"))
    };
    let (before, said) = run(&base);
    assert!(before == PASS && !said.contains("cut off"), "{said}");
    for (reason, named) in [("stop", false), ("length", true), ("content_filter", true)] {
        let p = base.by_id.get_mut("3").unwrap();
        p.finish_reason = Some(reason.into());
        let (verdict, said) = run(&base);
        assert_eq!(verdict, PASS);
        assert_eq!(
            said.contains("1 answer(s) of the baseline were cut off"),
            named,
            "{said}"
        );
    }
}

// A key that ends in a line end, as one from a file does, broke the header.
// Another control character could begin a header of its own; the message says
// so and does not show the key.
// @req(CP-79)
#[test]
fn a_key_with_a_control_character_is_refused_and_not_shown() {
    let d = Dir::new();
    let (set, _, _) = files(&d, &[(1, 'r', 'r')]);
    for (i, (key, refused)) in [
        ("test-key\n", false),
        ("test-key\r\n\r\n", false),
        ("test-key", false),
        ("test\r\nX-Other: key", true),
        ("test\nkey\n", true),
        ("test\tkey", true),
        ("test\u{7f}key", true),
    ]
    .into_iter()
    .enumerate()
    {
        let var = format!("CP_RC12_KEY_{i}");
        // SAFETY: only this test reads this variable.
        unsafe { std::env::set_var(&var, key) };
        // Nobody listens there: a key that is taken gives failed requests.
        let options = serving::EndpointOptions {
            base_url: "http://127.0.0.1:9/v1".into(),
            model: "m".into(),
            api_key_env: Some(var.clone()),
            ..Default::default()
        };
        match serving::run_endpoint(&set, &options, &d.path("p.jsonl")) {
            Ok(run) => assert!(!refused && run.errors == 1, "{key:?}"),
            Err(e) => {
                let said = format!("{e:#}");
                assert!(refused && said.contains(&var), "{key:?}: {said}");
                assert!(!said.contains("test") && !said.contains("Other"), "{said}");
            }
        }
    }
}

/// Accepts connections and says what the first line of each was.
fn listener() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut some = [0; 64];
            let mut conn = conn.unwrap();
            let n = conn.read(&mut some).unwrap_or(0);
            let text = String::from_utf8_lossy(&some[..n]).into_owned();
            // Before the other side learns that it is over.
            log.lock().unwrap().push(text);
            drop(conn);
        }
    });
    (port, seen)
}

// An index on this machine is not asked for through a proxy, whatever name
// the machine has there. One elsewhere is, as before, if the environment says
// so.
// @req(CP-79)
#[test]
fn a_proxy_is_asked_for_other_machines_only() {
    let d = Dir::new();
    let (port, here) = listener();
    let (proxy, asked) = listener();
    let proxy = format!("http://127.0.0.1:{proxy}");
    let env = [
        ("HTTPS_PROXY", proxy.as_str()),
        ("NO_PROXY", ""),
        ("no_proxy", ""),
    ];
    for (host, by_proxy) in [
        ("127.0.0.1", false),
        ("LOCALHOST", false),
        ("codeproof.invalid", true),
    ] {
        let index = format!("https://{host}:{port}/index.json");
        let (code, out) = d.run_with(&["pack", "search", "--index", &index], &env);
        assert_ne!(code, 0, "nobody speaks TLS there: {out}");
        let direct = here.lock().unwrap().drain(..).count();
        let proxied: Vec<_> = asked.lock().unwrap().drain(..).collect();
        assert_eq!(direct > 0, !by_proxy, "{host}: {out}");
        let connect = format!("CONNECT {host}:");
        assert_eq!(
            proxied.iter().any(|l| l.starts_with(&connect)),
            by_proxy,
            "{host} {out}"
        );
        assert!(by_proxy || proxied.is_empty(), "{host}: {proxied:?}");
    }
}

// `verify-log --witness-key` without `--witnesses` read no key: VALID, with a
// file that is no key, with one that is not there, and for a witness who
// never signed.
// @req(CP-79)
#[test]
fn a_witness_key_that_is_given_is_looked_at() {
    let d = Dir::new();
    for k in ["log", "wit", "other"] {
        d.ok(&["keygen", "--out-dir", k]);
    }
    let key = |k: &str| d.path(&format!("{k}/{KEY}.pem"));
    let [log, wit, other] = ["log", "wit", "other"].map(|k| format!("{k}/{KEY}.pub.pem"));
    translog::append(&d.path("a.jsonl"), "policy", br#"{"n":1}"#).unwrap();
    let cp = translog::checkpoint(&d.path("a.jsonl"), &key("log")).unwrap();
    let cp = translog::cosign(&d.path("a.jsonl"), &cp, &key("wit"), None).unwrap();
    let mut forged = cp.clone();
    forged.witnesses[0].signature_hex = "00".repeat(64);
    d.write("cp.json", serde_json::to_string(&cp).unwrap());
    d.write("forged.json", serde_json::to_string(&forged).unwrap());
    d.write("junk.pem", "not a key\n");
    for (cp, keys, witnesses, code, said) in [
        (
            "cp.json",
            &[&wit] as &[&String],
            "0",
            0,
            "1 of 1 given witnesses signed; none required",
        ),
        (
            "cp.json",
            &[&wit, &other],
            "0",
            0,
            "1 of 2 given witnesses signed; none required",
        ),
        (
            "cp.json",
            &[&wit, &other],
            "1",
            0,
            "1 of 2 given witnesses signed; 1 required",
        ),
        ("cp.json", &[&wit, &other], "2", 1, "1 of the 2 required"),
        (
            "cp.json",
            &[&log],
            "0",
            0,
            "0 of 1 given witnesses signed; none required",
        ),
        (
            "forged.json",
            &[&wit],
            "0",
            0,
            "0 of 1 given witnesses signed; none required",
        ),
        ("forged.json", &[&wit], "1", 1, "0 of the 1 required"),
        ("cp.json", &[&"junk.pem".to_string()], "0", 2, "junk.pem"),
        (
            "cp.json",
            &[&wit, &"none.pem".to_string()],
            "0",
            2,
            "none.pem",
        ),
        ("cp.json", &[], "0", 0, "holds\n"),
    ] {
        let mut args = vec![
            "audit",
            "verify-log",
            "a.jsonl",
            "--checkpoint",
            cp,
            "--key",
            &log,
            "--witnesses",
            witnesses,
        ];
        for k in keys {
            args.extend(["--witness-key", k]);
        }
        let (got, out) = d.run(&args);
        assert_eq!(got, code, "{args:?}: {out}");
        assert!(out.contains(said), "{args:?}: {out}");
        assert_eq!(out.contains("VALID: 1 entries"), code == 0, "{out}");
        let warned = out.contains("give --witnesses N");
        assert_eq!(
            warned,
            code == 0 && witnesses == "0" && !said.starts_with("1 of 1") && !keys.is_empty(),
            "{out}"
        );
    }
}

// An index that leaves the newest release out made `pack install NAME` add an
// older one beside it, without a word.
// @req(CP-79)
#[test]
fn an_older_pack_than_the_one_installed_is_not_added_in_silence() {
    let d = Dir::new();
    d.ok(&["keygen", "--out-dir", "k"]);
    for version in ["1.9.0", "1.10.0", "1.11.0-rc.1"] {
        d.write(
            "src/codeproof-pack.toml",
            format!("[pack]\nname = \"orders\"\nversion = \"{version}\"\nkinds = [\"benchmark\"]\nlicence = \"MIT\"\nsummary = \"s\"\nauthors = [\"a\"]\n\n[provenance]\nsource = \"s\"\nmethod = \"m\"\n"),
        )
        .write("src/data/a.jsonl", "{\"id\":1,\"input\":\"a\",\"expected\":\"b\"}\n");
        let bundle = pack::build(&d.path("src")).unwrap();
        let file = format!("{version}/{}", pack::bundle_file_name(&bundle));
        d.write(&file, serde_json::to_string(&bundle).unwrap());
        let key = d.path(&format!("k/{KEY}.pem"));
        let att = attest::sign(&d.path(&file), pack::PURPOSE, &key, None).unwrap();
        let att = serde_json::to_string(&att).unwrap();
        std::fs::write(pack::att_path(&d.path(&file)), att).unwrap();
        let index = pack::index(&d.path(version), None).unwrap();
        let index = serde_json::to_string(&index).unwrap();
        d.write(&format!("{version}/index.json"), index);
    }
    let trust = format!("k/{KEY}.pub.pem");
    for (version, spec, warned) in [
        ("1.9.0", "orders", false),
        ("1.10.0", "orders", false),
        ("1.10.0", "orders", false),
        ("1.9.0", "orders", true),
        ("1.9.0", "orders@1.9.0", false),
        ("1.11.0-rc.1", "orders@1.11.0-rc.1", false),
        // A pre-release is newer than a release before it.
        ("1.10.0", "orders", true),
    ] {
        let index = format!("{version}/index.json");
        let out = d.ok(&[
            "pack",
            "install",
            spec,
            "--index",
            &index,
            "--trust",
            &trust,
            "--allow-licence",
            "MIT",
        ]);
        assert!(
            out.contains(&format!("installed orders {version}")),
            "{out}"
        );
        assert_eq!(out.contains("is newer"), warned, "{version} {spec}: {out}");
    }
}
