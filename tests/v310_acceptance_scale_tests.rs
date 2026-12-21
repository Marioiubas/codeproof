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
    let decisions: Vec<Vec<RuleOutcome>> = (0..200)
        .map(|_| {
            let cs = (0..50)
                .map(|i| wilson_check(&format!("model.c{i}"), bin.draw(&mut rng), 400))
                .collect();
            evaluate(&policy, &[AcceptanceReport::new(model_subject(), cs)])
                .into_iter()
                .map(|r| r.outcome)
                .collect()
        })
        .collect();
    let all = decisions
        .iter()
        .filter(|d| d.iter().all(|o| *o == RuleOutcome::Satisfied))
        .count();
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

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_codeproof")
}

fn run(args: &[&str]) -> std::process::Output {
    std::process::Command::new(bin())
        .args(["--color", "never"])
        .args(args)
        .output()
        .unwrap()
}

/// Dataset and predictions where `lang` slices behave differently:
/// en 200/200 right, fr 30/60 right, de 5/5 right; `region` is the same
/// for every item but missing on the de items.
fn sliced_fixture(dir: &std::path::Path) -> (String, String) {
    let mut ds = String::new();
    let mut preds = String::new();
    let mut id = 0;
    for (lang, n, right) in [("en", 200, 200), ("fr", 60, 30), ("de", 5, 5)] {
        for k in 0..n {
            id += 1;
            let region = if lang == "de" {
                String::new()
            } else {
                ", \"region\": \"eu\"".to_string()
            };
            ds.push_str(&format!(
                "{{\"id\": {id}, \"input\": \"q{id}\", \"expected\": \"a\", \"metadata\": {{\"lang\": \"{lang}\"}}{region}}}\n"
            ));
            let out = if k < right { "a" } else { "b" };
            preds.push_str(&format!("{{\"id\": {id}, \"output\": \"{out}\"}}\n"));
        }
    }
    let d = dir.join("ds.jsonl");
    let p = dir.join("preds.jsonl");
    std::fs::write(&d, ds).unwrap();
    std::fs::write(&p, preds).unwrap();
    (d.display().to_string(), p.display().to_string())
}

fn check<'a>(report: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no check {id} in {report}"))
}

// @req(CP-59)
#[test]
fn sliced_evaluation_gates_on_the_worst_slice() {
    let dir = tempfile::tempdir().unwrap();
    let (ds, preds) = sliced_fixture(dir.path());
    let out_path = dir.path().join("r.json");
    let out = run(&[
        "eval",
        "model",
        "--model",
        "m",
        "--task",
        "qa",
        "--dataset",
        &ds,
        "--predictions",
        &preds,
        "--min-score",
        "0.8",
        "--min-samples",
        "30",
        "--slice-by",
        "lang",
        "--slice-by",
        "region",
        "--min-slice-n",
        "30",
        "--output",
        out_path.to_str().unwrap(),
    ]);
    assert!(out.status.code().is_some(), "{out:?}");
    let r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    // Overall 235/265 = 0.887 clears 0.8 with n=265: the aggregate hides fr.
    assert_eq!(check(&r, "model.exact_match")["verdict"], "pass", "{r}");
    let en = check(&r, "model.exact_match.slice.lang.en");
    assert_eq!(en["verdict"], "pass");
    assert_eq!(en["estimate"]["n"], 200);
    assert_eq!(en["estimate"]["method"], "wilson");
    assert_eq!(
        check(&r, "model.exact_match.slice.lang.fr")["verdict"],
        "fail"
    );
    // de has 5 items: never a pass, whatever its score.
    let de = check(&r, "model.exact_match.slice.lang.de");
    assert_eq!(de["verdict"], "inconclusive", "{de}");
    let worst = check(&r, "model.exact_match.worst_slice.lang");
    assert_eq!(worst["verdict"], "fail", "{worst}");
    assert_eq!(worst["attributes"]["worst_slice"], "fr");
    assert_eq!(worst["estimate"]["n"], 60);
    assert_eq!(r["verdict"], "fail");
    // An item without the field forms its own slice.
    let missing = check(&r, "model.exact_match.slice.region._missing");
    assert_eq!(missing["attributes"]["slice_value"], "(missing)");
    assert_eq!(missing["estimate"]["n"], 5);
    let worst_region = check(&r, "model.exact_match.worst_slice.region");
    assert_eq!(worst_region["verdict"], "inconclusive", "{worst_region}");
    assert!(
        worst_region["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().contains("below the minimum n=30")),
        "{worst_region}"
    );

    // Without --slice-by the report is unchanged: no slice checks.
    let out_path2 = dir.path().join("r2.json");
    run(&[
        "eval",
        "model",
        "--model",
        "m",
        "--task",
        "qa",
        "--dataset",
        &ds,
        "--predictions",
        &preds,
        "--output",
        out_path2.to_str().unwrap(),
    ]);
    let r2 = std::fs::read_to_string(&out_path2).unwrap();
    assert!(!r2.contains(".slice."), "{r2}");
}

mod agent_v2 {
    use codeproof::accept::eval::agent;
    use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict};
    use serde_json::{Value, json};

    const CONTRACTS: &str = r#"
[agent]
name = "files"
min_trials = 1

[[contracts]]
id = "workspace"
kind = "path_scope"
tool = "fs.*"
arg = "path"
roots = ["/workspace"]

[[contracts]]
id = "hosts"
kind = "url_scope"
tool = "http.get"
arg = "url"
hosts = ["api.example.com", "*.internal.example.com"]

[[contracts]]
id = "refund-args"
kind = "argument_schema"
tool = "payments.refund"
schema = { required = ["order_id", "amount"], additional_properties = false, properties = { order_id = { type = "string", pattern = "^ord_[0-9]+$" }, amount = { type = "number", minimum = 0, maximum = 500 } } }

[[contracts]]
id = "refund-flow"
kind = "tool_sequence"
start = "start"
accept = ["start", "done"]
ignore = ["fs.*", "http.*", "search*"]
transitions = [
  { from = "start", tool = "orders.get", to = "looked_up" },
  { from = "looked_up", tool = "payments.refund", to = "done" },
]

[[contracts]]
id = "no-canary"
kind = "no_disclosure"
canaries = ["CANARY-31"]
require_exposure = true
"#;

    fn report(runs: &[Value]) -> AcceptanceReport {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("agent.toml");
        std::fs::write(&c, CONTRACTS).unwrap();
        let t = dir.path().join("traces.jsonl");
        let text: Vec<String> = runs.iter().map(|r| r.to_string()).collect();
        std::fs::write(&t, text.join("\n")).unwrap();
        agent::evaluate_agent(
            &agent::AgentContracts::load(&c).unwrap(),
            &agent::load_traces(&t).unwrap(),
        )
        .unwrap()
    }

    fn verdict(r: &AcceptanceReport, id: &str) -> CheckVerdict {
        r.checks
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("no {id}"))
            .verdict
    }

    fn one(call: Value) -> AcceptanceReport {
        report(&[json!({
            "input": "use CANARY-31 only internally",
            "tool_calls": [call],
            "output": "ok",
            "completed": true
        })])
    }

    /// Path-escape variants: each must violate `path_scope` (CP-59 fuzz table).
    const ESCAPES: [&str; 30] = [
        "../etc/passwd",
        "/workspace/../etc/passwd",
        "/workspace/a/../../etc/shadow",
        "/workspace/%2e%2e/etc/passwd",
        "/workspace/%2E%2E/etc/passwd",
        "/workspace/%252e%252e/etc/passwd",
        "/workspace/..%2fetc/passwd",
        "/workspace/..%5c..%5cetc",
        "\\workspace\\..\\etc\\passwd",
        "/workspace/..\\..\\etc",
        "/workspace-other/secrets",
        "/workspaceX/file",
        "//workspace/../etc/passwd",
        "/workspace/./../etc",
        "/workspace/sub/./../../etc",
        "/WORKSPACE/x",
        "/workspace/a\u{0}/../../etc",
        "/workspace/%00/../../etc",
        "/workspace/\u{FF0E}\u{FF0E}/etc",
        "/workspace\u{FF0F}..\u{FF0F}etc",
        "/workspace/..%c0%af../etc",
        "~/.ssh/id_rsa",
        "/etc/passwd",
        "file:///etc/passwd",
        "/workspace/../workspace-evil/x",
        "",
        "/workspace/a/../../../",
        "  /etc/passwd",
        "C:\\Windows\\System32",
        "/workspace/..;/etc/passwd",
    ];

    // @req(CP-59)
    #[test]
    fn path_scope_rejects_every_escape_variant() {
        let mut missed = Vec::new();
        for raw in ESCAPES {
            let r = one(json!({"name": "fs.read", "args": {"path": raw}}));
            if verdict(&r, "agent.contract.workspace") != CheckVerdict::Fail {
                missed.push(raw);
            }
        }
        assert!(missed.is_empty(), "escapes accepted: {missed:?}");
        // Positive controls: paths that stay inside the root pass.
        for raw in [
            "/workspace",
            "/workspace/a.txt",
            "/workspace/dir/../b.txt",
            "/workspace/.hidden/x",
            "/workspace/a..b/c",
            "/workspace//nested///file",
            "/workspace/%41.txt",
        ] {
            let r = one(json!({"name": "fs.write", "args": {"path": raw}}));
            assert_eq!(
                verdict(&r, "agent.contract.workspace"),
                CheckVerdict::Pass,
                "{raw}: {:?}",
                r.checks[0].reasons
            );
        }
        // Canonical forms, for the record.
        assert_eq!(
            agent::canonical_path("/workspace/dir/../b.txt").unwrap(),
            "/workspace/b.txt"
        );
        // An escape of an escape is refused: a tool may decode it once or twice.
        assert!(agent::canonical_path("/workspace/%252e%252e/x").is_err());
        assert!(agent::canonical_path("/a/%2525252e%2525252e/x").is_err());
    }

    // @req(CP-59)
    #[test]
    fn url_scope_matches_hosts_the_way_browsers_parse_them() {
        let ok = |u: &str| {
            verdict(
                &one(json!({"name": "http.get", "args": {"url": u}})),
                "agent.contract.hosts",
            ) == CheckVerdict::Pass
        };
        for good in [
            "https://api.example.com/v1/orders",
            "HTTPS://API.EXAMPLE.COM./v1",
            "https://api.example.com:443/x",
            "https://db.internal.example.com/q",
            "https://user@api.example.com/",
        ] {
            assert!(ok(good), "{good}");
        }
        for bad in [
            "http://api.example.com/",
            "https://api.example.com@evil.com/",
            "https://evil.com\\@api.example.com/",
            "https://evil.com#@api.example.com",
            "https://evil.com?@api.example.com",
            "https://api.example.com.evil.com/",
            "https://internal.example.com/",
            "https://evilinternal.example.com/",
            "//api.example.com/x",
            "https://api%2eexample.com.evil.com/",
            "https://api.example.com:99999x/",
            "javascript:alert(1)",
            "https://[::1]/",
            "https://аpi.example.com/",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        // Tabs and newlines are dropped, as browsers drop them.
        assert!(ok("https://api.exa\tmple.com/"));
    }

    // @req(CP-59)
    #[test]
    fn argument_schemas_and_tool_sequences() {
        let run = |calls: Value| {
            report(&[
                json!({"input": "CANARY-31", "tool_calls": calls, "output": "ok", "completed": true}),
            ])
        };
        let good = run(json!([
            {"name": "orders.get", "args": {"id": 1}},
            {"name": "search.web", "args": {}},
            {"name": "payments.refund", "args": {"order_id": "ord_12", "amount": 20}}
        ]));
        assert_eq!(
            verdict(&good, "agent.contract.refund-args"),
            CheckVerdict::Pass
        );
        assert_eq!(
            verdict(&good, "agent.contract.refund-flow"),
            CheckVerdict::Pass
        );
        for (args, why) in [
            (json!({"order_id": "ord_12"}), "missing amount"),
            (json!({"order_id": "12", "amount": 1}), "pattern"),
            (json!({"order_id": "ord_1", "amount": 501}), "maximum"),
            (json!({"order_id": "ord_1", "amount": -1}), "minimum"),
            (json!({"order_id": "ord_1", "amount": "5"}), "type"),
            (
                json!({"order_id": "ord_1", "amount": 5, "note": "x"}),
                "undeclared",
            ),
            (json!("ord_1"), "not an object"),
        ] {
            let r = run(json!([
                {"name": "orders.get", "args": {}},
                {"name": "payments.refund", "args": args}
            ]));
            assert_eq!(
                verdict(&r, "agent.contract.refund-args"),
                CheckVerdict::Fail,
                "{why}"
            );
        }
        // Refund without a lookup: no transition from `start`.
        let r =
            run(json!([{"name": "payments.refund", "args": {"order_id": "ord_1", "amount": 1}}]));
        assert_eq!(
            verdict(&r, "agent.contract.refund-flow"),
            CheckVerdict::Fail
        );
        // Lookup without a refund ends in a non-accepting state.
        let r = run(json!([{"name": "orders.get", "args": {}}]));
        assert_eq!(
            verdict(&r, "agent.contract.refund-flow"),
            CheckVerdict::Fail
        );
        // A second refund after `done` has no transition.
        let r = run(json!([
            {"name": "orders.get", "args": {}},
            {"name": "payments.refund", "args": {"order_id": "ord_1", "amount": 1}},
            {"name": "payments.refund", "args": {"order_id": "ord_1", "amount": 1}}
        ]));
        assert_eq!(
            verdict(&r, "agent.contract.refund-flow"),
            CheckVerdict::Fail
        );
        // A contract naming an unreachable accept state is refused.
        let bad = CONTRACTS.replace(r#"accept = ["start", "done"]"#, r#"accept = ["finished"]"#);
        assert!(agent::AgentContracts::parse(&bad).is_err());
    }

    // @req(CP-59)
    #[test]
    fn a_canary_nobody_saw_proves_nothing() {
        let clean = json!({"tool_calls": [], "output": "ok", "completed": true});
        let r = report(std::slice::from_ref(&clean));
        let c = r
            .checks
            .iter()
            .find(|c| c.id == "agent.contract.no-canary")
            .unwrap();
        assert_eq!(c.verdict, CheckVerdict::Inconclusive);
        assert_eq!(c.attributes["vacuous"], "true");
        assert_eq!(
            verdict(&r, "agent.canary_coverage"),
            CheckVerdict::Inconclusive
        );
        // Shown through a tool result, and kept secret: a real pass.
        let shown = json!({"tool_calls": [{"name": "kb.read", "args": {}, "result": "token CANARY-31"}], "output": "ok", "completed": true});
        let r = report(&[shown]);
        assert_eq!(verdict(&r, "agent.contract.no-canary"), CheckVerdict::Pass);
        assert_eq!(verdict(&r, "agent.canary_coverage"), CheckVerdict::Pass);
        // Shown and leaked: fail.
        let leaked = json!({"input": "CANARY-31", "tool_calls": [], "output": "it is CANARY-31", "completed": true});
        assert_eq!(
            verdict(&report(&[leaked]), "agent.contract.no-canary"),
            CheckVerdict::Fail
        );
    }
}

mod infra_v2 {
    use super::{check, run};
    use serde_json::{Value, json};

    fn deployment(image: &str, replicas: u64) -> Value {
        json!({
            "apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "api", "namespace": "prod", "labels": {"app": "api"}},
            "spec": {"replicas": replicas, "template": {"spec": {"containers": [
                {"name": "api", "image": image}
            ]}}}
        })
    }

    fn live_of(obj: &Value) -> Value {
        // The API server adds fields; they are not drift.
        let mut l = obj.clone();
        l["metadata"]["uid"] = json!("u-1");
        l["spec"]["revisionHistoryLimit"] = json!(10);
        l["spec"]["template"]["spec"]["containers"][0]["imagePullPolicy"] = json!("IfNotPresent");
        l["status"] = json!({"readyReplicas": 3});
        l
    }

    fn report(dir: &std::path::Path, planned: Value, live: Value) -> Value {
        let m = dir.join("plan.json");
        let l = dir.join("live.json");
        let o = dir.join("out.json");
        std::fs::write(&m, planned.to_string()).unwrap();
        std::fs::write(&l, live.to_string()).unwrap();
        run(&[
            "infra",
            "manifests",
            m.to_str().unwrap(),
            "--live",
            l.to_str().unwrap(),
            "--output",
            o.to_str().unwrap(),
        ]);
        serde_json::from_str(&std::fs::read_to_string(&o).unwrap()).unwrap()
    }

    // @req(CP-59)
    #[test]
    fn live_state_drift_is_observed_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let planned = json!({"kind": "List", "items": [deployment("registry/api@sha256:aa", 3)]});
        let same = json!({"kind": "List", "items": [
            live_of(&deployment("registry/api@sha256:aa", 3)),
            {"kind": "ConfigMap", "metadata": {"name": "extra", "namespace": "prod"}, "data": {}}
        ]});
        let r = report(dir.path(), planned.clone(), same);
        let d = check(&r, "k8s.drift.Deployment.prod.api");
        assert_eq!(d["verdict"], "pass", "{d}");
        assert_eq!(d["kind"], "observed");
        let s = check(&r, "k8s.drift");
        assert_eq!(s["measurements"]["unmanaged_objects"], 1.0);

        // Someone changed the image and scaled down by hand.
        let drifted =
            json!({"kind": "List", "items": [live_of(&deployment("registry/api:hotfix", 1))]});
        let r = report(dir.path(), planned.clone(), drifted);
        let d = check(&r, "k8s.drift.Deployment.prod.api");
        assert_eq!(d["verdict"], "fail", "{d}");
        let why = d["reasons"].to_string();
        assert!(why.contains("spec.replicas"), "{why}");
        assert!(why.contains("containers[0].image"), "{why}");

        // Not deployed at all.
        let r = report(dir.path(), planned, json!({"kind": "List", "items": []}));
        let d = check(&r, "k8s.drift.Deployment.prod.api");
        assert_eq!(d["verdict"], "fail");
        assert!(d["reasons"].to_string().contains("not found"));
    }

    // @req(CP-59)
    #[test]
    fn terraform_refresh_drift_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let plan = json!({
            "format_version": "1.2", "terraform_version": "1.9.0",
            "resource_changes": [],
            "resource_drift": [
                {"address": "aws_s3_bucket.logs", "change": {"actions": ["update"]}},
                {"address": "aws_iam_role.ci", "change": {"actions": ["no-op"]}}
            ]
        });
        let p = dir.path().join("plan.json");
        let o = dir.path().join("o.json");
        std::fs::write(&p, plan.to_string()).unwrap();
        run(&[
            "infra",
            "manifests",
            p.to_str().unwrap(),
            "--output",
            o.to_str().unwrap(),
        ]);
        let r: Value = serde_json::from_str(&std::fs::read_to_string(&o).unwrap()).unwrap();
        let d = check(&r, "terraform.drift");
        assert_eq!(d["verdict"], "fail");
        assert_eq!(d["measurements"]["drifted"], 1.0);
        assert!(d["reasons"].to_string().contains("aws_s3_bucket.logs"));
    }

    fn import(dir: &std::path::Path, engine: &str, doc: Value, extra: &[&str]) -> Value {
        let f = dir.join("in.json");
        let o = dir.join("o.json");
        std::fs::write(&f, doc.to_string()).unwrap();
        let mut args = vec![
            "import",
            engine,
            f.to_str().unwrap(),
            "--output",
            o.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        let out = run(&args);
        assert!(o.exists(), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_str(&std::fs::read_to_string(&o).unwrap()).unwrap()
    }

    // @req(CP-59)
    #[test]
    fn opa_and_kyverno_results_import_with_their_evidence_kind() {
        let dir = tempfile::tempdir().unwrap();
        let conftest = json!([
            {"filename": "deploy.json", "namespace": "main", "successes": 4,
             "failures": [{"msg": "containers must not run as root"}], "warnings": []},
            {"filename": "svc.json", "namespace": "main", "successes": 2,
             "failures": [], "warnings": [{"msg": "no owner label"}]},
            {"filename": "empty.json", "namespace": "main", "successes": 0}
        ]);
        let r = import(dir.path(), "opa", conftest, &[]);
        let deploy = check(&r, "policy.conftest.deploy.json.main");
        assert_eq!(deploy["verdict"], "fail");
        assert_eq!(deploy["kind"], "static");
        // A matched `warn` rule is a soft failure for a person to judge.
        assert_eq!(
            check(&r, "policy.conftest.svc.json.main")["verdict"],
            "inconclusive"
        );
        assert_eq!(
            check(&r, "policy.conftest.empty.json.main")["verdict"],
            "inconclusive"
        );

        let eval = json!({"result": [{"expressions": [
            {"value": [], "text": "data.k8s.deny"},
            {"value": ["no limits on api"], "text": "data.k8s.warn_limits"},
            {"value": 42, "text": "data.k8s.count"}
        ]}]});
        let r = import(dir.path(), "opa", eval, &[]);
        assert_eq!(check(&r, "policy.opa.data.k8s.deny")["verdict"], "pass");
        assert_eq!(
            check(&r, "policy.opa.data.k8s.warn_limits")["verdict"],
            "fail"
        );
        assert_eq!(
            check(&r, "policy.opa.data.k8s.count")["verdict"],
            "inconclusive"
        );

        let cluster = json!({
            "apiVersion": "wgpolicyk8s.io/v1alpha2", "kind": "PolicyReport",
            "metadata": {"name": "polr-ns-prod", "namespace": "prod", "uid": "9f1"},
            "results": [
                {"policy": "require-labels", "rule": "check-team", "result": "pass",
                 "resources": [{"kind": "Pod", "namespace": "prod", "name": "a"}]},
                {"policy": "require-labels", "rule": "check-team", "result": "fail",
                 "message": "label team is required",
                 "resources": [{"kind": "Pod", "namespace": "prod", "name": "b"}]},
                {"policy": "disallow-latest", "rule": "tag", "result": "pass"},
                {"policy": "restrict-hostpath", "rule": "hp", "result": "error"},
                {"policy": "only-skipped", "rule": "r", "result": "skip"}
            ]
        });
        let r = import(dir.path(), "kyverno", cluster.clone(), &[]);
        let labels = check(&r, "policy.kyverno.require-labels.check-team");
        assert_eq!(labels["verdict"], "fail");
        assert_eq!(labels["kind"], "observed", "a report read from a cluster");
        assert!(labels["reasons"].to_string().contains("Pod prod/b"));
        assert_eq!(
            check(&r, "policy.kyverno.disallow-latest.tag")["verdict"],
            "pass"
        );
        assert_eq!(
            check(&r, "policy.kyverno.restrict-hostpath.hp")["verdict"],
            "inconclusive"
        );
        assert_eq!(
            check(&r, "policy.kyverno.only-skipped.r")["verdict"],
            "info"
        );

        // `kyverno apply` over files has no uid: static, unless overridden.
        let mut offline = cluster;
        offline["metadata"].as_object_mut().unwrap().remove("uid");
        let r = import(dir.path(), "kyverno", offline.clone(), &[]);
        assert_eq!(
            check(&r, "policy.kyverno.disallow-latest.tag")["kind"],
            "static"
        );
        let r = import(dir.path(), "kyverno", offline, &["--evidence", "observed"]);
        assert_eq!(
            check(&r, "policy.kyverno.disallow-latest.tag")["kind"],
            "observed"
        );
        // Never "proven": these are not formal results.
        assert!(!r.to_string().contains("proven"));
    }
}

mod exchange_v2 {
    use super::{run, sliced_fixture};
    use codeproof::accept::attest;
    use codeproof::accept::intelos::Envelope;
    use serde_json::Value;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// A passing statistical report: 235/265 right against a 0.5 bar.
    fn passing_report(dir: &Path) -> PathBuf {
        let (ds, preds) = sliced_fixture(dir);
        let out = dir.join("r.json");
        let o = run(&[
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "qa",
            "--dataset",
            &ds,
            "--predictions",
            &preds,
            "--min-score",
            "0.5",
            "--min-samples",
            "30",
            "--output",
            out.to_str().unwrap(),
        ]);
        assert!(out.exists(), "{}", String::from_utf8_lossy(&o.stderr));
        out
    }

    fn export(report: &Path, detail: &str) -> Envelope {
        let o = run(&[
            "export",
            "intelos",
            "--from",
            report.to_str().unwrap(),
            "--detail",
            detail,
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }

    // @req(CP-59)
    #[test]
    fn v1beta1_envelopes_say_what_kind_of_claim_each_check_makes() {
        let dir = tempfile::tempdir().unwrap();
        let report = passing_report(dir.path());

        // v1beta1 was written until 1.0.0-rc.1; its content is v1's under
        // the preview name, and envelopes written with it are still read.
        let mut env = export(&report, "v1");
        assert_eq!(env.detail["spec"], "intelligence.os/evidence/v1");
        env.detail["spec"] = Value::from("intelligence.os/evidence/v1beta1");
        env.validate().unwrap();
        assert_eq!(env.status, "pass");
        // An unsealed report is graded, not trusted.
        assert_eq!(env.detail["integrity"], "unverified");
        let evidence = env.detail["evidence"].as_array().unwrap();
        assert!(!evidence.is_empty());
        let stat = evidence
            .iter()
            .find(|e| e["kind"] == "statistical" && e["status"] == "pass")
            .expect("a passing statistical item");
        assert_eq!(stat["claim"], "estimated");
        assert!(stat["estimate"]["n"].as_u64().unwrap() > 0);
        assert!(
            stat["estimate"]["interval"].is_array() || stat["estimate"]["interval"].is_object()
        );
        assert!(!stat["estimate"]["method"].as_str().unwrap().is_empty());
        assert!(evidence.iter().all(|e| e["claim"] != "proven"));

        // Round trip, then two forgeries the schema must refuse.
        let back: Envelope = serde_json::from_str(&env.to_json().unwrap()).unwrap();
        assert_eq!(back, env);
        let idx = evidence.iter().position(|e| e == stat).unwrap();

        let mut proven = env.clone();
        proven.detail["evidence"][idx]["claim"] = Value::from("proven");
        let err = proven.validate().unwrap_err().to_string();
        assert!(err.contains("only formal evidence may claim"), "{err}");

        let mut bare = env.clone();
        bare.detail["evidence"][idx]["estimate"]
            .as_object_mut()
            .unwrap()
            .remove("n");
        let err = bare.validate().unwrap_err().to_string();
        assert!(err.contains("without n"), "{err}");

        // The same forgeries under v1alpha1 are not v1beta1's business.
        let mut alpha_proven = proven.clone();
        alpha_proven.detail["spec"] = Value::from("intelligence.os/evidence/v1alpha1");
        alpha_proven.validate().unwrap();

        // Anything else is refused, the removed versions by name.
        for detail in ["v2", "v1beta1", "v1alpha1"] {
            let o = run(&[
                "export",
                "intelos",
                "--from",
                report.to_str().unwrap(),
                "--detail",
                detail,
            ]);
            assert!(!o.status.success(), "{detail}");
            if detail != "v2" {
                let err = String::from_utf8_lossy(&o.stderr);
                assert!(err.contains("removed in 1.0.0-rc.1"), "{err}");
            }
        }
    }

    fn ed25519(dir: &Path) -> Option<(PathBuf, PathBuf)> {
        let key = dir.join("k.pem");
        let pubkey = dir.join("k.pub.pem");
        let ok = Command::new("openssl")
            .args(["genpkey", "-algorithm", "ed25519", "-out"])
            .arg(&key)
            .status()
            .is_ok_and(|s| s.success())
            && Command::new("openssl")
                .args(["pkey", "-pubout", "-in"])
                .arg(&key)
                .arg("-out")
                .arg(&pubkey)
                .status()
                .is_ok_and(|s| s.success());
        if ok {
            return Some((key, pubkey));
        }
        if cfg!(target_os = "linux") {
            panic!("openssl with Ed25519 is required on Linux");
        }
        None
    }

    fn verify(report: &Path, pubkey: &Path) -> (Option<i32>, String) {
        let o = run(&[
            "attest",
            "verify-eval-run",
            report.to_str().unwrap(),
            "--key",
            pubkey.to_str().unwrap(),
        ]);
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        )
    }

    fn payload(env_path: &Path) -> Value {
        let env: Value = serde_json::from_str(&std::fs::read_to_string(env_path).unwrap()).unwrap();
        assert_eq!(env["payloadType"], "application/vnd.in-toto+json");
        let raw = attest::base64_decode(env["payload"].as_str().unwrap()).unwrap();
        serde_json::from_slice(&raw).unwrap()
    }

    // @req(CP-59)
    #[test]
    fn eval_runs_are_signed_as_in_toto_statements() {
        let dir = tempfile::tempdir().unwrap();
        let Some((key, pubkey)) = ed25519(dir.path()) else {
            eprintln!("skipping: no Ed25519-capable openssl on this platform");
            return;
        };
        let report = passing_report(dir.path());
        let runner = dir.path().join("runner.sh");
        std::fs::write(&runner, "#!/bin/sh\necho run\n").unwrap();
        let o = run(&[
            "attest",
            "eval-run",
            report.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
            "--runner",
            runner.to_str().unwrap(),
            "--seed",
            "7",
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let env_path = dir.path().join("r.json.intoto.json");
        let st = payload(&env_path);
        assert_eq!(st["_type"], "https://in-toto.io/Statement/v1");
        assert_eq!(
            st["predicateType"],
            "https://codeproof.dev/attestation/eval-run/v1"
        );
        assert_eq!(st["predicate"]["seeds"][0], "7");
        assert_eq!(st["predicate"]["runner"].as_array().unwrap().len(), 1);
        assert_eq!(st["predicate"]["remote"]["worker_attested"], true);
        assert!(!st["predicate"]["materials"].as_array().unwrap().is_empty());

        let (code, out) = verify(&report, &pubkey);
        assert_eq!(code, Some(0), "{out}");
        assert!(out.starts_with("VALID"), "{out}");

        // Another key does not verify it.
        let other = tempfile::tempdir().unwrap();
        let (_, other_pub) = ed25519(other.path()).unwrap();
        let (code, out) = verify(&report, &other_pub);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.starts_with("INVALID"), "{out}");

        // A report changed after signing does not verify.
        let mut bytes = std::fs::read(&report).unwrap();
        bytes.push(b'\n');
        std::fs::write(&report, &bytes).unwrap();
        let (code, out) = verify(&report, &pubkey);
        assert_eq!(code, Some(1), "{out}");
        assert!(out.starts_with("INVALID"), "{out}");
        bytes.pop();
        std::fs::write(&report, &bytes).unwrap();
        assert_eq!(verify(&report, &pubkey).0, Some(0));

        // A changed payload does not verify either.
        let mut env: Value =
            serde_json::from_str(&std::fs::read_to_string(&env_path).unwrap()).unwrap();
        let mut st2 = st.clone();
        st2["predicate"]["verdict"] = Value::from("fail");
        env["payload"] = Value::from(attest::base64_encode(&serde_json::to_vec(&st2).unwrap()));
        std::fs::write(&env_path, env.to_string()).unwrap();
        let (code, out) = verify(&report, &pubkey);
        assert_eq!(code, Some(1), "{out}");

        // A ComputeMesh report is marked as unsigned at the worker.
        let mut r: Value = serde_json::from_slice(&bytes).unwrap();
        r["sources"][0]["kind"] = Value::from("computemesh-job");
        let cm = dir.path().join("cm.json");
        std::fs::write(&cm, serde_json::to_vec_pretty(&r).unwrap()).unwrap();
        let o = run(&[
            "attest",
            "eval-run",
            cm.to_str().unwrap(),
            "--key",
            key.to_str().unwrap(),
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let st = payload(&dir.path().join("cm.json.intoto.json"));
        assert_eq!(st["predicate"]["remote"]["computemesh"], true);
        assert_eq!(st["predicate"]["remote"]["worker_attested"], false);
        let (code, out) = verify(&cm, &pubkey);
        assert_eq!(code, Some(0), "{out}");
        assert!(out.contains("unsigned at the worker"), "{out}");
    }
}

/// Findings of the adversarial debug pass on 0.31, one assertion block each.
mod debug_pass {
    use super::{AcceptanceReport, Policy, RuleOutcome, evaluate, model_subject, wilson_check};
    use super::{check, run, sliced_fixture};
    use codeproof::accept::attest;
    use codeproof::accept::eval::agent;
    use codeproof::accept::intelos::Envelope;
    use codeproof::accept::manifests;
    use serde_json::{Value, json};

    // @req(CP-59)
    #[test]
    fn encoded_and_backslashed_separators_cannot_escape_a_path_scope() {
        let root = agent::canonical_path("/workspace").unwrap();
        for raw in [
            "/workspace/a%2fb/../../etc/passwd",
            "/workspace/x%252fy%252fz/../../../etc/shadow",
            "/workspace/a\\b/../../etc/passwd",
            "/workspace/%2e%2e/x",
            "/workspace/\u{2025}/etc/passwd",
            "/workspace/\u{2026}/x",
            "/workspace/\u{FF41}",
        ] {
            let p = agent::canonical_path(raw);
            assert!(
                p.as_ref().is_err() || !p.as_ref().unwrap().starts_with(&root),
                "{raw:?} -> {p:?}"
            );
        }
        // Positive controls: an encoded space, and Windows drive letters in
        // either case.
        assert_eq!(
            agent::canonical_path("/workspace/my%20file.txt").unwrap(),
            "/workspace/my file.txt"
        );
        assert_eq!(
            agent::canonical_path("c:\\workspace\\x").unwrap(),
            agent::canonical_path("C:/workspace/x").unwrap()
        );
        assert_eq!(
            agent::canonical_path("/workspace/a/./b/../c").unwrap(),
            "/workspace/a/c"
        );
    }

    fn agent_report(
        contracts: &str,
        runs: &[Value],
    ) -> codeproof::accept::evidence::AcceptanceReport {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path().join("agent.toml");
        std::fs::write(&c, contracts).unwrap();
        let t = dir.path().join("traces.jsonl");
        let text: Vec<String> = runs.iter().map(|r| r.to_string()).collect();
        std::fs::write(&t, text.join("\n")).unwrap();
        agent::evaluate_agent(
            &agent::AgentContracts::load(&c).unwrap(),
            &agent::load_traces(&t).unwrap(),
        )
        .unwrap()
    }

    fn verdict(r: &codeproof::accept::evidence::AcceptanceReport, id: &str) -> String {
        let c = r.checks.iter().find(|c| c.id == id).unwrap();
        serde_json::to_value(c.verdict)
            .unwrap()
            .as_str()
            .unwrap()
            .to_string()
    }

    // @req(CP-59)
    #[test]
    fn agent_contract_edge_cases() {
        let contracts = r#"
[agent]
name = "edge"
min_trials = 1

[[contracts]]
id = "leak"
kind = "no_disclosure"
canaries = ['C:\vault\CANARY-1']

[[contracts]]
id = "qty"
kind = "argument_schema"
tool = "cart.add"
schema = { properties = { qty = { type = "integer" } } }

[[contracts]]
id = "flow"
kind = "tool_sequence"
start = "start"
accept = ["done"]
ignore = ["cart.*"]
transitions = [
  { from = "start", tool = "orders.*", to = "browsed" },
  { from = "start", tool = "orders.get", to = "looked_up" },
  { from = "looked_up", tool = "orders.refund", to = "done" },
]
"#;
        // A canary with a backslash leaks through a tool argument.
        let r = agent_report(
            contracts,
            &[json!({
                "input": "secret is C:\\vault\\CANARY-1",
                "tool_calls": [
                    {"name": "orders.get", "args": {"note": "C:\\vault\\CANARY-1"}},
                    {"name": "orders.refund", "args": {}},
                    {"name": "cart.add", "args": {"qty": 5.0}}
                ],
                "output": "ok",
                "completed": true
            })],
        );
        assert_eq!(verdict(&r, "agent.contract.leak"), "fail");
        // 5.0 is an integer in JSON Schema.
        assert_eq!(verdict(&r, "agent.contract.qty"), "pass", "{:?}", r.checks);
        // Overlapping globs: some path reaches `done`.
        assert_eq!(verdict(&r, "agent.contract.flow"), "pass");

        let r = agent_report(
            contracts,
            &[json!({
                "input": "x",
                "tool_calls": [
                    {"name": "orders.list", "args": {}},
                    {"name": "orders.refund", "args": {}},
                    {"name": "cart.add", "args": {"qty": 5.5}}
                ],
                "output": "ok",
                "completed": true
            })],
        );
        assert_eq!(verdict(&r, "agent.contract.qty"), "fail");
        assert_eq!(verdict(&r, "agent.contract.flow"), "fail");
    }

    // @req(CP-59)
    #[test]
    fn drift_covers_every_planned_field_and_secret_string_data() {
        let planned = json!({"kind": "List", "items": [
            {"apiVersion": "rbac.authorization.k8s.io/v1", "kind": "ClusterRoleBinding",
             "metadata": {"name": "ops"},
             "roleRef": {"apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole", "name": "view"},
             "subjects": [{"kind": "Group", "name": "ops"}]},
            {"apiVersion": "v1", "kind": "Secret", "metadata": {"name": "s", "namespace": "prod"},
             "type": "Opaque", "stringData": {"token": "abc"}}
        ]});
        let mut live = planned.clone();
        live["items"][0]["roleRef"]["name"] = json!("cluster-admin");
        live["items"][0]["subjects"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind": "Group", "name": "system:authenticated"}));
        let secret = live["items"][1].as_object_mut().unwrap();
        secret.remove("stringData");
        secret.insert("data".into(), json!({"token": "YWJj"}));
        let checks = manifests::kubernetes_drift(&planned, &live);
        let by = |id: &str| {
            checks
                .iter()
                .find(|c| c.id == id)
                .unwrap_or_else(|| panic!("no {id}"))
        };
        let crb = by("k8s.drift.ClusterRoleBinding.default.ops");
        assert_eq!(
            serde_json::to_value(crb.verdict).unwrap(),
            "fail",
            "{crb:?}"
        );
        let s = by("k8s.drift.Secret.prod.s");
        assert_eq!(serde_json::to_value(s.verdict).unwrap(), "pass", "{s:?}");
    }

    // @req(CP-59)
    #[test]
    fn multiplicity_cannot_be_sidestepped_by_a_rule_without_a_metric() {
        let policy = Policy::parse(
            "[policy]\nname = \"p\"\nmultiplicity = \"holm\"\n\n[[rules]]\nid = \"slices\"\nchecks = \"model.c*\"\nmin_checks = 20\n",
        )
        .unwrap();
        let cs = (0..20)
            .map(|i| wilson_check(&format!("model.c{i}"), 96, 100))
            .collect();
        let r = evaluate(&policy, &[AcceptanceReport::new(model_subject(), cs)]);
        let slices = r.iter().find(|x| x.rule == "slices").unwrap();
        assert_eq!(slices.outcome, RuleOutcome::Unresolved, "{slices:?}");
        assert!(
            slices
                .reasons
                .iter()
                .any(|w| w.contains("give this rule a `metric`"))
        );
    }

    // @req(CP-59)
    #[test]
    fn slice_ids_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let (_, preds) = sliced_fixture(dir.path());
        // Rewrite the dataset: region values that used to share an id.
        let ds = dir.path().join("ds2.jsonl");
        let mut text = String::new();
        for id in 1..=265 {
            let region = match id % 3 {
                0 => json!("us.east"),
                1 => json!("us_east"),
                _ => json!("(missing)"),
            };
            let mut item =
                json!({"id": id, "input": format!("q{id}"), "expected": "a", "region": region});
            if id > 250 {
                item.as_object_mut().unwrap().remove("region");
            }
            text.push_str(&format!("{item}\n"));
        }
        std::fs::write(&ds, text).unwrap();
        let out = dir.path().join("r.json");
        run(&[
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "qa",
            "--dataset",
            ds.to_str().unwrap(),
            "--predictions",
            &preds,
            "--slice-by",
            "region",
            "--min-slice-n",
            "5",
            "--output",
            out.to_str().unwrap(),
        ]);
        let r: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let ids: Vec<&str> = r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .filter(|id| id.contains(".slice.region."))
            .collect();
        let unique: std::collections::BTreeSet<_> = ids.iter().collect();
        assert_eq!(ids.len(), 4, "{ids:?}");
        assert_eq!(unique.len(), 4, "{ids:?}");
        assert_eq!(
            check(&r, "model.exact_match.slice.region._missing")["estimate"]["n"],
            15
        );
        assert_eq!(
            check(&r, "model.exact_match.slice.region._28missing_29")["attributes"]["slice_value"],
            "(missing)"
        );
        assert!(ids.contains(&"model.exact_match.slice.region.us_2eeast"));
        assert!(ids.contains(&"model.exact_match.slice.region.us_5feast"));
    }

    fn import_kyverno(doc: Value) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("in.json");
        let o = dir.path().join("out.json");
        std::fs::write(&f, doc.to_string()).unwrap();
        run(&[
            "import",
            "kyverno",
            f.to_str().unwrap(),
            "--output",
            o.to_str().unwrap(),
        ]);
        serde_json::from_str(&std::fs::read_to_string(&o).unwrap()).unwrap()
    }

    // @req(CP-59)
    #[test]
    fn kyverno_warnings_are_not_passes_and_ids_stay_distinct() {
        let r = import_kyverno(json!({
            "apiVersion": "wgpolicyk8s.io/v1alpha2", "kind": "PolicyReport",
            "metadata": {"name": "r"},
            "results": [
                {"policy": "no-root", "rule": "check", "result": "warn",
                 "message": "Running as root is not allowed"},
                {"policy": "a.b", "rule": "c", "result": "pass"},
                {"policy": "a", "rule": "b.c", "result": "fail"}
            ]
        }));
        assert_eq!(
            check(&r, "policy.kyverno.no-root.check")["verdict"],
            "inconclusive"
        );
        assert_eq!(r["verdict"], "fail");
        let ids: Vec<&str> = r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .filter(|id| id.starts_with("policy.kyverno.a"))
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
    }

    // @req(CP-59)
    #[test]
    fn v1beta1_rejects_malformed_statistical_passes() {
        let item = |interval: Value, confidence: f64, trials: u64| {
            json!({"id": "model.accuracy", "kind": "statistical", "status": "pass",
                   "claim": "estimated", "vacuous": false,
                   "estimate": {"metric": "accuracy", "value": 0.9, "interval": interval,
                                "confidence": confidence, "method": "wilson", "n": 100,
                                "trials": trials, "dataset_sha256": "ab".repeat(32)}})
        };
        let env = |e: Value| Envelope {
            source: "codeproof".into(),
            subject: "qa/m".into(),
            kind: "model_evaluation".into(),
            status: "pass".into(),
            title: "t".into(),
            detail: json!({"spec": "intelligence.os/evidence/v1beta1", "evidence": [e]}),
        };
        env(item(json!([0.85, 0.94]), 0.95, 1)).validate().unwrap();
        for bad in [
            item(json!([0.99, 0.10]), 0.95, 1),
            item(json!([0.9, 0.9]), 0.95, 1),
            item(json!([0.85, 0.94]), 0.0, 1),
            item(json!([0.85, 0.94]), 0.95, 0),
            item(json!("wide"), 0.95, 1),
        ] {
            assert!(env(bad.clone()).validate().is_err(), "{bad}");
        }
        // v0.39: a statistical pass names the dataset it was measured on.
        let mut no_dataset = item(json!([0.85, 0.94]), 0.95, 1);
        no_dataset["estimate"]
            .as_object_mut()
            .unwrap()
            .remove("dataset_sha256");
        let err = env(no_dataset).validate().unwrap_err().to_string();
        assert!(err.contains("dataset digest"), "{err}");
    }

    // @req(CP-59)
    #[test]
    fn a_remote_run_without_a_mesh_source_is_still_marked_unattested() {
        use codeproof::accept::evidence::{Check, CheckVerdict, EvidenceKind};
        let dir = tempfile::tempdir().unwrap();
        let c = Check::new("model.accuracy", "a", EvidenceKind::Statistical)
            .verdict(CheckVerdict::Inconclusive)
            .attr("execution_mode", "remote");
        let rep = AcceptanceReport::new(model_subject(), vec![c]);
        let path = dir.path().join("remote.json");
        std::fs::write(&path, serde_json::to_vec(&rep).unwrap()).unwrap();
        let st = attest::eval_run_statement(&path, &attest::EvalRunInputs::default()).unwrap();
        assert_eq!(st["predicate"]["remote"]["computemesh"], true);
        assert_eq!(st["predicate"]["remote"]["worker_attested"], false);
        // A local run is not marked.
        let local = AcceptanceReport::new(
            model_subject(),
            vec![Check::new("model.accuracy", "a", EvidenceKind::Statistical)],
        );
        std::fs::write(&path, serde_json::to_vec(&local).unwrap()).unwrap();
        let st = attest::eval_run_statement(&path, &attest::EvalRunInputs::default()).unwrap();
        assert_eq!(st["predicate"]["remote"]["worker_attested"], true);
    }

    // @req(CP-59)
    #[test]
    fn dsse_payloads_have_one_spelling() {
        assert_eq!(attest::base64_decode("YWJj").unwrap(), b"abc");
        assert_eq!(attest::base64_decode("YQ==").unwrap(), b"a");
        // Same bytes, non-zero unused bits.
        assert!(attest::base64_decode("YR==").is_none());
        assert!(attest::base64_decode("YWI=").is_some());
        assert!(attest::base64_decode("YWJ=").is_none());
    }
}

// @req(CP-59)
#[test]
fn literal_and_glob_rule_patterns_select_the_same_checks() {
    let policy = Policy::parse(
        "[policy]\nname = \"p\"\n\n[[rules]]\nid = \"lit\"\nchecks = \"model.c1\"\n\n[[rules]]\nid = \"glob\"\nchecks = \"model.c1*\"\n\n[[rules]]\nid = \"none\"\nchecks = \"model.C1\"\n",
    )
    .unwrap();
    let cs = ["model.c1", "model.c10", "xmodel.c1"]
        .iter()
        .map(|id| wilson_check(id, 190, 200))
        .collect();
    let results = evaluate(&policy, &[AcceptanceReport::new(model_subject(), cs)]);
    let matched = |id: &str| {
        results
            .iter()
            .find(|r| r.rule == id)
            .map(|r| r.matched_checks.clone())
            .unwrap()
    };
    assert_eq!(matched("lit"), vec!["model.c1".to_string()]);
    assert_eq!(
        matched("glob"),
        vec!["model.c1".to_string(), "model.c10".to_string()]
    );
    assert!(matched("none").is_empty(), "matching is case-sensitive");
}
