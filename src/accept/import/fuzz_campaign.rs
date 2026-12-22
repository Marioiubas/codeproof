//! Fuzzing campaign ledgers as `observed` evidence: did every required target
//! get its CPU-hours, at one named implementation, on workers the caller
//! trusts, with no crash?
//!
//! The format is AegisQ's `fuzz-run-hours.json` (`cargo xtask fuzz-ledger`),
//! but nothing that tool concluded is read: totals, verdicts and status pages
//! are ignored and every hour is judged again from the records. A ledger is a
//! claim by whoever wrote it, so what decides comes from the caller:
//!
//! - **the implementation** (`--implementation`), a SHA-256 the ledger must
//!   name;
//! - **the targets** (`--target`). A target no ledger mentions is
//!   inconclusive, never left out;
//! - **the workers** (`--workers`), a TOML list with an approval for each;
//! - **the monitor records** (`--monitor`) for remote workers: GitHub's own
//!   record of a run's jobs (`GET /repos/…/actions/runs/N/attempts/M/jobs`).
//!
//! What counts for a run is the smallest of its CPU time, its elapsed time
//! and, on a GitHub-hosted worker, the time GitHub saw the fuzzing step run.
//! Not counted, and listed with the reason: time the fuzzer reported about
//! itself, runs at another implementation, workers not listed, runs without a
//! matching monitor record, repeated runs (also a copy under a new run id),
//! and every run of a self-reporting distributed worker (`computemesh`).
//! A crash at the implementation fails its target whoever found it.
//!
//! A passed campaign says that the time was spent and nothing crashed. It
//! never says that the code has no defect.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail, ensure};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Events of workers that report on themselves. Never counted.
const SELF_REPORTED: &str = "computemesh";
/// Clock slack in seconds: GitHub's times have no fraction, and neither have
/// a ledger's start and end.
const SLACK: f64 = 2.0;
const MAX_FILE: u64 = 64 << 20;

#[derive(Debug, Clone)]
pub struct FuzzCampaignOptions {
    /// SHA-256 of the implementation, as 64 lower-case hex digits
    pub implementation: String,
    /// Every target that must qualify
    pub targets: Vec<String>,
    /// CPU-hours each target needs
    pub hours: f64,
    pub workers: PathBuf,
    pub monitors: Vec<PathBuf>,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Class {
    Local,
    GithubHosted,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Worker {
    id: String,
    class: Class,
    monitoring: String,
    approved_by: String,
    approved_on: toml::value::Datetime,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workers {
    #[serde(default)]
    worker: Vec<Worker>,
}

/// One target of one ledger, as claimed.
struct Run<'a> {
    ledger: &'a Value,
    record: &'a Value,
    target: &'a str,
}

#[derive(Default)]
struct Tally {
    counted: f64,
    monitored: f64,
    runs: usize,
    crashes: Vec<String>,
    refused: BTreeMap<String, f64>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn seconds(v: &Value, key: &str) -> Option<f64> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite() && *x >= 0.0)
}

fn is_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `started_at` and `finished_at` (or `completed_at`) of a record.
fn span(v: &Value, end: &str) -> Option<(Timestamp, Timestamp)> {
    let at = |k: &str| text(v, k).parse::<Timestamp>().ok();
    let (a, b) = (at("started_at")?, at(end)?);
    (a <= b).then_some((a, b))
}

fn length((a, b): (Timestamp, Timestamp)) -> f64 {
    (b.as_millisecond() - a.as_millisecond()) as f64 / 1000.0
}

fn read(path: &Path, kind: &str, sources: &mut Vec<SourceRef>) -> Result<String> {
    let meta =
        std::fs::metadata(path).with_context(|| format!("Failed to read {}", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_FILE,
        "{} is not a file of at most {MAX_FILE} bytes",
        path.display()
    );
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    sources.push(SourceRef {
        kind: kind.into(),
        path: path.display().to_string(),
        digest: format!("sha256:{}", sha256_hex(&bytes)),
    });
    String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8", path.display()))
}

fn workers(path: &Path, sources: &mut Vec<SourceRef>) -> Result<BTreeMap<String, Worker>> {
    let file: Workers = toml::from_str(&read(path, "fuzz-workers", sources)?)
        .with_context(|| format!("{} is not a worker list", path.display()))?;
    let mut out = BTreeMap::new();
    for w in file.worker {
        ensure!(
            [&w.id, &w.monitoring, &w.approved_by]
                .iter()
                .all(|s| !s.trim().is_empty())
                && w.approved_on.date.is_some(),
            "{}: worker `{}` needs an id, its monitoring, and who approved it and when",
            path.display(),
            w.id
        );
        let id = w.id.clone();
        ensure!(
            out.insert(id.clone(), w).is_none(),
            "{}: worker `{id}` is listed twice",
            path.display()
        );
    }
    Ok(out)
}

/// When GitHub saw the fuzzing step of `target` run, or why its record does
/// not cover this run.
fn github_step(run: &Run, jobs: &[Value]) -> Result<(Timestamp, Timestamp), String> {
    let id = text(run.ledger, "run_id");
    let parts = id
        .split_once('.')
        .and_then(|(r, a)| Some((r.parse::<u64>().ok()?, a.parse::<u64>().ok()?)));
    let Some((run_id, attempt)) = parts else {
        return Err("the run id is not RUN.ATTEMPT".into());
    };
    let name = format!("Fuzz {}", run.target);
    let mine: Vec<&Value> = jobs
        .iter()
        .filter(|j| {
            j.get("run_id").and_then(Value::as_u64) == Some(run_id)
                && j.get("run_attempt").and_then(Value::as_u64) == Some(attempt)
                && text(j, "name") == name
        })
        .collect();
    let [job] = mine.as_slice() else {
        return Err(format!(
            "no single monitored job for run {id} ({} found)",
            mine.len()
        ));
    };
    let commit = text(run.ledger, "commit");
    if commit.is_empty() || text(job, "head_sha") != commit {
        return Err("the monitored job ran another commit".into());
    }
    if text(job, "conclusion") != "success" {
        return Err("the monitored job did not succeed".into());
    }
    if text(job, "runner_group_name") != "GitHub Actions" {
        return Err("the monitored job did not run on a GitHub-hosted runner".into());
    }
    let steps: Vec<&Value> = job
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| text(s, "name").starts_with("Fuzz ") && text(s, "name").ends_with(" s"))
        .collect();
    let [step] = steps.as_slice() else {
        return Err("the monitored job has no single fuzzing step".into());
    };
    span(step, "completed_at").ok_or_else(|| "the monitored step has no times".into())
}

/// The seconds of one run that count, and whether an outside record covers
/// them; or why none count.
fn judge(
    run: &Run,
    opts: &FuzzCampaignOptions,
    workers: &BTreeMap<String, Worker>,
    jobs: &[Value],
) -> Result<(f64, bool), String> {
    if text(run.ledger, "event") == SELF_REPORTED {
        return Err("reported by a distributed worker about itself".into());
    }
    if text(run.ledger, "implementation_sha256") != opts.implementation {
        return Err("not at the named implementation".into());
    }
    let (Some(cpu), Some(wall)) = (
        seconds(run.record, "cpu_seconds"),
        seconds(run.record, "wall_seconds"),
    ) else {
        return Err("no CPU time measured outside the fuzzer".into());
    };
    if !is_digest(text(run.record, "binary_sha256")) {
        return Err("the fuzzed binary is not named".into());
    }
    let Some(ran) = span(run.record, "finished_at") else {
        return Err("no start and end time".into());
    };
    if wall > length(ran) + SLACK {
        return Err("claims more time than passed between its start and end".into());
    }
    let id = text(run.ledger, "worker");
    let Some(worker) = workers.get(id) else {
        return Err(format!("worker `{id}` is not in the trusted list"));
    };
    let counted = cpu.min(wall);
    match worker.class {
        Class::Local => Ok((counted, false)),
        Class::GithubHosted => {
            let step = github_step(run, jobs)?;
            let slack = jiff::SignedDuration::from_secs(SLACK as i64);
            if ran.0 + slack < step.0 || ran.1 > step.1 + slack {
                return Err("ran outside the monitored step".into());
            }
            Ok((counted.min(length(step)), true))
        }
    }
}

pub fn import(ledgers: &[PathBuf], opts: &FuzzCampaignOptions) -> Result<AcceptanceReport> {
    ensure!(!ledgers.is_empty(), "no ledger given");
    ensure!(
        is_digest(&opts.implementation),
        "the implementation must be a SHA-256 of 64 lower-case hex digits"
    );
    ensure!(
        opts.hours.is_finite() && opts.hours > 0.0,
        "the hours per target must be a positive number"
    );
    let required: BTreeSet<&str> = opts.targets.iter().map(String::as_str).collect();
    ensure!(!required.is_empty(), "no required target given");
    ensure!(
        required.len() == opts.targets.len() && !required.contains(""),
        "a required target is empty or named twice"
    );

    let mut sources = Vec::new();
    let trusted = workers(&opts.workers, &mut sources)?;
    let mut jobs = Vec::new();
    for m in &opts.monitors {
        let v: Value = serde_json::from_str(&read(m, "github-jobs", &mut sources)?)
            .with_context(|| format!("{} is not JSON", m.display()))?;
        let Some(list) = v.get("jobs").and_then(Value::as_array) else {
            bail!(
                "{} has no `jobs`: not GitHub's record of a run",
                m.display()
            );
        };
        jobs.extend(list.iter().cloned());
    }
    let mut docs = Vec::new();
    for l in ledgers {
        let v: Value = serde_json::from_str(&read(l, "fuzz-ledger", &mut sources)?)
            .with_context(|| format!("{} is not JSON", l.display()))?;
        ensure!(
            v.get("targets").is_some_and(Value::is_object) && !text(&v, "run_id").is_empty(),
            "{} is not a fuzzing ledger: it needs a run_id and targets",
            l.display()
        );
        docs.push(v);
    }

    let mut tallies: BTreeMap<&str, Tally> =
        required.iter().map(|t| (*t, Tally::default())).collect();
    let mut seen: BTreeSet<(&str, String)> = BTreeSet::new();
    let (mut self_reported, mut elsewhere, mut unknown) = (0.0, 0usize, BTreeSet::new());
    let mut unlisted_crashes = Vec::new();
    for ledger in &docs {
        let entries = ledger.get("targets").and_then(Value::as_object);
        for (target, record) in entries.into_iter().flatten() {
            let claimed = seconds(record, "seconds").unwrap_or(0.0);
            if text(ledger, "event") == SELF_REPORTED {
                self_reported += claimed;
            }
            let exit = record.get("exit_status").and_then(Value::as_i64);
            let here = text(ledger, "implementation_sha256") == opts.implementation;
            if exit != Some(0) && !here {
                elsewhere += 1;
            }
            let Some(t) = tallies.get_mut(target.as_str()) else {
                unknown.insert(target.clone());
                if exit != Some(0) && here {
                    unlisted_crashes.push(format!(
                        "`{target}` crashed or failed in run {} and is not a required target",
                        text(ledger, "run_id")
                    ));
                }
                continue;
            };
            let run = Run {
                ledger,
                record,
                target,
            };
            let run_id = text(ledger, "run_id");
            if exit != Some(0) {
                if here {
                    t.crashes.push(match exit {
                        Some(s) => format!("run {run_id} crashed or failed (exit status {s})"),
                        None => format!("run {run_id} does not say how it ended"),
                    });
                } else {
                    *t.refused
                        .entry("crashed or failed at another implementation".into())
                        .or_default() += claimed;
                }
                continue;
            }
            let verdict = judge(&run, opts, &trusted, &jobs).and_then(|ok| {
                // The same run again, or the same measurement under a new id.
                let fresh = seen.insert((target, format!("run {run_id}")))
                    & seen.insert((
                        target,
                        format!(
                            "{} {} {} {}",
                            text(ledger, "worker"),
                            text(record, "started_at"),
                            text(record, "finished_at"),
                            text(record, "binary_sha256")
                        ),
                    ));
                if fresh {
                    Ok(ok)
                } else {
                    Err("a run counted already".into())
                }
            });
            match verdict {
                Ok((s, monitored)) => {
                    t.counted += s;
                    t.runs += 1;
                    if monitored {
                        t.monitored += s;
                    }
                }
                Err(why) => *t.refused.entry(why).or_default() += claimed,
            }
        }
    }

    let need = opts.hours * 3600.0;
    let mut checks = Vec::new();
    for (target, t) in &tallies {
        let mut c = Check::new(
            format!("fuzz.{}", id_part(target)),
            format!(
                "{} CPU-hours of fuzzing `{target}` without a crash",
                opts.hours
            ),
            EvidenceKind::Observed,
        )
        .measure("cpu_hours", t.counted / 3600.0)
        .measure("externally_monitored_hours", t.monitored / 3600.0)
        .measure("required_hours", opts.hours)
        .measure("counted_runs", t.runs as f64)
        .measure("crashed_runs", t.crashes.len() as f64)
        .attr("target", target.to_string());
        for r in &t.crashes {
            c = c.reason(r.clone());
        }
        let verdict = if !t.crashes.is_empty() {
            CheckVerdict::Fail
        } else if t.counted >= need {
            CheckVerdict::Pass
        } else {
            c = c.reason(format!(
                "{:.2} of {} CPU-hours count",
                // Never rounded up to the requirement.
                (t.counted / 36.0).floor() / 100.0,
                opts.hours
            ));
            CheckVerdict::Inconclusive
        };
        for (why, s) in &t.refused {
            c = c.reason(format!(
                "{:.2} claimed hours not counted: {why}",
                s / 3600.0
            ));
        }
        checks.push(c.verdict(verdict));
    }
    let mut info = Check::new(
        "fuzz.not-counted",
        "Reported next to the campaign, not counted in it",
        EvidenceKind::Observed,
    )
    .measure("self_reported_hours", self_reported / 3600.0)
    .measure("crashed_runs_at_other_implementations", elsewhere as f64)
    .measure("targets_not_required", unknown.len() as f64);
    if !unknown.is_empty() {
        info = info.reason(format!(
            "in a ledger but not required: {}",
            unknown
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // A crash of this implementation is never only a footnote: a caller who
    // left the target out has to see it.
    let verdict = if unlisted_crashes.is_empty() {
        CheckVerdict::Info
    } else {
        CheckVerdict::Fail
    };
    for c in unlisted_crashes {
        info = info.reason(c);
    }
    checks.push(info.verdict(verdict));

    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Software,
            name: opts
                .subject
                .clone()
                .unwrap_or_else(|| "fuzz-campaign".into()),
            version: None,
            digest: Some(format!("sha256:{}", opts.implementation)),
        },
        checks,
    );
    report.sources = sources;
    report.limitations = vec![
        "Fuzzing finds defects; hours without a crash do not show that there are none.".into(),
        "The ledgers and monitor records are read as given; none is signed. Fetching a monitor record from GitHub again is the check on it.".into(),
        "A `local` worker has no outside monitor: whoever approved it vouches for its records.".into(),
        "A monitor record shows that the fuzzing step ran that long at that commit; what the step does is in the workflow file at that commit.".into(),
        "Whether the binary was built from the named implementation is the ledger's claim.".into(),
    ];
    Ok(report)
}

fn id_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
