//! `import fuzz-campaign` (CP-73): only hours measured outside the fuzzer, at
//! the named implementation, on a trusted and, when remote, monitored worker
//! count. Every refusal is checked beside a control that passes.

use codeproof::accept::evidence::{AcceptanceReport, CheckVerdict, EvidenceKind};
use codeproof::accept::import::fuzz_campaign::{FuzzCampaignOptions, import};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;

const WORKERS: &str = r#"
[[worker]]
id = "bench-1"
class = "local"
monitoring = "a machine of the owner"
approved_by = "Test Owner"
approved_on = 2027-01-01

[[worker]]
id = "github-hosted"
class = "github-hosted"
monitoring = "GitHub's record of each job"
approved_by = "Test Owner"
approved_on = 2027-01-01
"#;

fn implementation() -> String {
    "f".repeat(64)
}

/// One hour of `jar` in run 7.1 on `worker`.
fn ledger(worker: &str) -> Value {
    json!({
        "run_id": "7.1", "event": "workflow_dispatch", "commit": "c1", "worker": worker,
        "implementation_sha256": implementation(),
        "targets": {"jar": {
            "seconds": 3600, "exit_status": 0, "cpu_seconds": 3600.0, "wall_seconds": 3601.0,
            "started_at": "2027-01-01T10:00:02Z", "finished_at": "2027-01-01T11:00:03Z",
            "binary_sha256": "b".repeat(64)
        }}
    })
}

fn jobs() -> Value {
    json!({"jobs": [
        {"name": "Select", "run_id": 7, "run_attempt": 1},
        {"name": "Fuzz jar", "run_id": 7, "run_attempt": 1, "head_sha": "c1",
         "conclusion": "success", "runner_group_name": "GitHub Actions",
         "steps": [
            {"name": "Build", "started_at": "2027-01-01T09:50:00Z", "completed_at": "2027-01-01T10:00:00Z"},
            {"name": "Fuzz 3600 s", "started_at": "2027-01-01T10:00:01Z", "completed_at": "2027-01-01T11:00:04Z"}
         ]}
    ]})
}

struct Case {
    dir: tempfile::TempDir,
    ledgers: Vec<PathBuf>,
    opts: FuzzCampaignOptions,
}

/// A campaign that needs one hour of `jar`.
fn case(ledgers: &[Value], monitor: Option<Value>) -> Case {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: String, s: String| {
        let p = dir.path().join(name);
        std::fs::write(&p, s).unwrap();
        p
    };
    let workers = write("workers.toml".into(), WORKERS.into());
    let monitors = monitor
        .map(|m| write("jobs.json".into(), m.to_string()))
        .into_iter()
        .collect();
    let ledgers = ledgers
        .iter()
        .enumerate()
        .map(|(i, l)| write(format!("ledger-{i}.json"), l.to_string()))
        .collect();
    Case {
        ledgers,
        opts: FuzzCampaignOptions {
            implementation: implementation(),
            targets: vec!["jar".into()],
            hours: 1.0,
            workers,
            monitors,
            subject: None,
        },
        dir,
    }
}

impl Case {
    fn report(&self) -> AcceptanceReport {
        import(&self.ledgers, &self.opts).unwrap()
    }
}

fn jar(r: &AcceptanceReport) -> (CheckVerdict, f64, String) {
    let c = r.checks.iter().find(|c| c.id == "fuzz.jar").unwrap();
    (c.verdict, c.measurements["cpu_hours"], c.reasons.join("; "))
}

// @req(CP-73)
#[test]
fn measured_hours_on_trusted_workers_qualify() {
    for (worker, monitor, monitored) in
        [("bench-1", None, 0.0), ("github-hosted", Some(jobs()), 1.0)]
    {
        let r = case(&[ledger(worker)], monitor).report();
        assert_eq!(r.verdict, CheckVerdict::Pass, "{worker}: {:?}", r.checks);
        let c = &r.checks[0];
        assert_eq!(c.kind, EvidenceKind::Observed);
        assert_eq!(c.measurements["cpu_hours"], 1.0);
        assert_eq!(c.measurements["externally_monitored_hours"], monitored);
        assert_eq!(
            r.subject.digest.as_deref(),
            Some(format!("sha256:{}", implementation()).as_str())
        );
        assert!(r.sources.iter().all(|s| s.digest.starts_with("sha256:")));
    }
    // Several threads do not make more hours than passed.
    let mut l = ledger("bench-1");
    l["targets"]["jar"]["cpu_seconds"] = json!(90000.0);
    let (_, hours, _) = jar(&case(&[l], None).report());
    assert!(hours < 1.001, "{hours}");
}

// @req(CP-73)
#[test]
fn a_claim_without_its_evidence_does_not_count() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit); 14] = [
        ("about itself", |l| l["event"] = json!("computemesh")),
        ("named implementation", |l| {
            l["implementation_sha256"] = json!("e".repeat(64))
        }),
        ("named implementation", |l| {
            l["implementation_sha256"] = Value::Null
        }),
        ("no CPU time", |l| {
            l["targets"]["jar"]["cpu_seconds"] = Value::Null
        }),
        ("no CPU time", |l| {
            l["targets"]["jar"]["cpu_seconds"] = json!("3600")
        }),
        ("no CPU time", |l| {
            l["targets"]["jar"]["wall_seconds"] = json!(-1)
        }),
        ("binary is not named", |l| {
            l["targets"]["jar"]["binary_sha256"] = json!("abc")
        }),
        ("no start and end", |l| {
            l["targets"]["jar"]["started_at"] = Value::Null
        }),
        ("no start and end", |l| {
            l["targets"]["jar"]["finished_at"] = json!("2026-01-01T00:00:00Z")
        }),
        ("more time than passed", |l| {
            l["targets"]["jar"]["wall_seconds"] = json!(86400.0)
        }),
        ("trusted list", |l| l["worker"] = json!("someone")),
        ("trusted list", |l| l["worker"] = Value::Null),
        ("not RUN.ATTEMPT", |l| l["run_id"] = json!("7")),
        ("no single monitored job", |l| l["run_id"] = json!("8.1")),
    ];
    for (want, edit) in cases {
        let mut l = ledger("github-hosted");
        edit(&mut l);
        // Whatever the tool that wrote the ledger concluded is not read.
        l["total_seconds"] = json!(999_999);
        l["qualified"] = json!(true);
        let r = case(&[l], Some(jobs())).report();
        let (verdict, hours, why) = jar(&r);
        assert_eq!(verdict, CheckVerdict::Inconclusive, "{want}: {why}");
        assert_eq!(hours, 0.0, "{want}");
        assert!(why.contains(want), "{want}: {why}");
        assert_eq!(r.verdict, CheckVerdict::Inconclusive);
    }
}

// @req(CP-73)
#[test]
fn a_hosted_run_counts_only_within_githubs_record() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit); 9] = [
        ("no single monitored job", |j| j["run_attempt"] = json!(2)),
        ("no single monitored job", |j| j["name"] = json!("Fuzz oci")),
        ("another commit", |j| j["head_sha"] = json!("c2")),
        ("did not succeed", |j| j["conclusion"] = json!("cancelled")),
        ("GitHub-hosted runner", |j| {
            j["runner_group_name"] = json!("Default")
        }),
        ("no single fuzzing step", |j| {
            j["steps"][1]["name"] = json!("Sleep")
        }),
        ("no times", |j| j["steps"][1]["completed_at"] = Value::Null),
        ("outside the monitored step", |j| {
            j["steps"][1]["completed_at"] = json!("2027-01-01T10:01:00Z")
        }),
        ("outside the monitored step", |j| {
            j["steps"][1]["started_at"] = json!("2027-01-01T10:30:00Z")
        }),
    ];
    for (want, edit) in cases {
        let mut m = jobs();
        edit(&mut m["jobs"][1]);
        let (verdict, hours, why) = jar(&case(&[ledger("github-hosted")], Some(m)).report());
        assert_eq!((verdict, hours), (CheckVerdict::Inconclusive, 0.0), "{why}");
        assert!(why.contains(want), "{want}: {why}");
    }
    // Without a record, and with the job listed twice.
    let (v, _, _) = jar(&case(&[ledger("github-hosted")], None).report());
    assert_eq!(v, CheckVerdict::Inconclusive);
    let mut twice = jobs();
    let job = twice["jobs"][1].clone();
    twice["jobs"].as_array_mut().unwrap().push(job);
    let (v, _, why) = jar(&case(&[ledger("github-hosted")], Some(twice)).report());
    assert_eq!(v, CheckVerdict::Inconclusive);
    assert!(why.contains("2 found"), "{why}");
}

// @req(CP-73)
#[test]
fn a_copied_run_counts_once() {
    let half = |run: &str, from: &str, to: &str| {
        let mut l = ledger("bench-1");
        l["run_id"] = json!(run);
        let t = &mut l["targets"]["jar"];
        t["cpu_seconds"] = json!(1800.0);
        t["wall_seconds"] = json!(1800.0);
        t["started_at"] = json!(from);
        t["finished_at"] = json!(to);
        l
    };
    let a = half("a", "2027-01-01T10:00:00Z", "2027-01-01T10:30:00Z");
    // The control: two different half hours make one.
    let b = half("b", "2027-01-01T11:00:00Z", "2027-01-01T11:30:00Z");
    let r = case(&[a.clone(), b], None).report();
    assert_eq!(jar(&r).0, CheckVerdict::Pass);
    // The same file twice, and the same measurement under another run id.
    let renamed = half("c", "2027-01-01T10:00:00Z", "2027-01-01T10:30:00Z");
    for second in [a.clone(), renamed] {
        let (v, hours, why) = jar(&case(&[a.clone(), second], None).report());
        assert_eq!((v, hours), (CheckVerdict::Inconclusive, 0.5), "{why}");
        assert!(why.contains("counted already"), "{why}");
    }
}

// @req(CP-73)
#[test]
fn a_crash_fails_and_a_missing_target_is_inconclusive() {
    // A crash at the implementation, even one a distributed worker found.
    let mut crash = ledger("");
    crash["event"] = json!("computemesh");
    crash["run_id"] = json!("cm");
    crash["targets"]["jar"]["exit_status"] = json!(77);
    let r = case(&[ledger("bench-1"), crash.clone()], None).report();
    assert_eq!(jar(&r).0, CheckVerdict::Fail);
    assert_eq!(r.verdict, CheckVerdict::Fail);
    // An entry that does not say how it ended is not a clean one.
    crash["targets"]["jar"]["exit_status"] = Value::Null;
    let r = case(&[ledger("bench-1"), crash.clone()], None).report();
    assert_eq!(jar(&r).0, CheckVerdict::Fail);
    // At another implementation it is reported, and does not decide.
    crash["implementation_sha256"] = json!("0".repeat(64));
    let r = case(&[ledger("bench-1"), crash], None).report();
    assert_eq!(jar(&r).0, CheckVerdict::Pass);
    let info = r
        .checks
        .iter()
        .find(|c| c.id == "fuzz.not-counted")
        .unwrap();
    assert_eq!(info.verdict, CheckVerdict::Info);
    assert_eq!(
        info.measurements["crashed_runs_at_other_implementations"],
        1.0
    );
    assert_eq!(info.measurements["self_reported_hours"], 1.0);
    // A crash in a target the caller left out still fails the campaign.
    let mut other = ledger("bench-1");
    other["targets"]["oci"] = json!({"seconds": 5, "exit_status": 77});
    let r = case(&[other.clone()], None).report();
    assert_eq!(jar(&r).0, CheckVerdict::Pass);
    assert_eq!(r.verdict, CheckVerdict::Fail);
    other["targets"]["oci"]["exit_status"] = json!(0);
    assert_eq!(case(&[other], None).report().verdict, CheckVerdict::Pass);
    // A required target no ledger names keeps the campaign from passing.
    let mut c = case(&[ledger("bench-1")], None);
    c.opts.targets.push("oci".into());
    let r = c.report();
    assert_eq!(jar(&r).0, CheckVerdict::Pass);
    assert_eq!(r.verdict, CheckVerdict::Inconclusive);
    // One second short is short, and is not rounded up to the requirement.
    let mut short = ledger("bench-1");
    short["targets"]["jar"]["cpu_seconds"] = json!(3599.0);
    let (v, _, why) = jar(&case(&[short], None).report());
    assert_eq!(v, CheckVerdict::Inconclusive);
    assert!(why.contains("0.99 of 1 CPU-hours"), "{why}");
}

// @req(CP-73)
#[test]
fn unusable_input_is_an_error() {
    let ok = case(&[ledger("bench-1")], None);
    assert!(import(&ok.ledgers, &ok.opts).is_ok());
    assert!(import(&[], &ok.opts).is_err());
    type Edit = fn(&mut FuzzCampaignOptions);
    let edits: [Edit; 7] = [
        |o| o.implementation = "abc".into(),
        |o| o.implementation = "F".repeat(64),
        |o| o.targets.clear(),
        |o| o.targets.push("jar".into()),
        |o| o.hours = 0.0,
        |o| o.hours = f64::NAN,
        |o| o.workers = "missing.toml".into(),
    ];
    for (i, edit) in edits.iter().enumerate() {
        let mut o = ok.opts.clone();
        edit(&mut o);
        assert!(import(&ok.ledgers, &o).is_err(), "edit {i}");
    }
    for bad in ["[]", "{", r#"{"run_id": "1"}"#, r#"{"targets": {}}"#] {
        std::fs::write(&ok.ledgers[0], bad).unwrap();
        assert!(import(&ok.ledgers, &ok.opts).is_err(), "{bad}");
    }
    for (from, to) in [
        ("approved_by = \"Test Owner\"", "approved_by = \"\""),
        ("approved_on = 2027-01-01\n", ""),
        ("class = \"local\"", "class = \"computemesh\""),
        ("\"bench-1\"", "\"github-hosted\""),
    ] {
        let c = case(&[ledger("bench-1")], None);
        std::fs::write(&c.opts.workers, WORKERS.replacen(from, to, 1)).unwrap();
        assert!(import(&c.ledgers, &c.opts).is_err(), "{from}");
    }
}

// @req(CP-73)
#[test]
fn the_command_line_exits_by_verdict() {
    let run = |l: Value| {
        let c = case(&[l], None);
        let o = Command::new(env!("CARGO_BIN_EXE_codeproof"))
            .args(["import", "fuzz-campaign", "ledger-0.json"])
            .args(["--implementation", &implementation()])
            .args([
                "--workers",
                "workers.toml",
                "--target",
                "jar",
                "--hours",
                "1",
            ])
            .current_dir(c.dir.path())
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        (o.status.code(), v["verdict"].clone())
    };
    assert_eq!(run(ledger("bench-1")), (Some(0), json!("pass")));
    assert_eq!(run(ledger("other")), (Some(3), json!("inconclusive")));
    let mut crash = ledger("bench-1");
    crash["targets"]["jar"]["exit_status"] = json!(1);
    assert_eq!(run(crash), (Some(1), json!("fail")));
}
