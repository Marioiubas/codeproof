//! Infrastructure verification: runtime health probes as `observed`
//! evidence about an `infrastructure` subject.
//!
//! A probe file (TOML) lists commands, each with an expected exit code and
//! an optional required substring of its output. Every probe runs
//! `attempts` times with a per-attempt timeout. A probe passes when every
//! attempt succeeds. It fails when an attempt ran to completion and did not
//! succeed. It is inconclusive when an attempt timed out or could not
//! start. Each attempt is judged on its own output alone, and one that timed
//! out is stopped with all that is still in its process group (not a daemon
//! that made one of its own). What a probe that ended leaves
//! running goes on, since a later one may need it (`port-forward &`). Probes
//! are commands run with the caller's permissions, like the project's test
//! command; they are not sandboxed.
//!
//! ```toml
//! [target]
//! name = "payments-prod"
//! environment = "production"
//!
//! [[probes]]
//! id = "health"
//! command = "curl -fsS https://payments.internal/healthz"
//! expect_output = "ok"
//! attempts = 3
//! timeout_secs = 10
//! ```
//!
//! Static checks of deployment configuration come from importers (AegisQ
//! `probe` for TLS and SSH, for example) and are not duplicated here.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeFile {
    pub target: Target,
    #[serde(default)]
    pub probes: Vec<Probe>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub name: String,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub id: String,
    #[serde(default)]
    pub description: Option<String>,
    pub command: String,
    #[serde(default)]
    pub expect_exit: i32,
    #[serde(default)]
    pub expect_output: Option<String>,
    #[serde(default = "one")]
    pub attempts: usize,
    #[serde(default = "ten")]
    pub timeout_secs: u64,
}

fn one() -> usize {
    1
}
fn ten() -> u64 {
    10
}

pub fn load(path: &Path) -> Result<(ProbeFile, String)> {
    let raw = std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let text = String::from_utf8(raw.clone()).context("probe file is not UTF-8")?;
    let f: ProbeFile =
        toml::from_str(&text).with_context(|| format!("{} is not a probe file", path.display()))?;
    let mut seen = std::collections::BTreeSet::new();
    for p in &f.probes {
        if !seen.insert(&p.id) {
            bail!("probe id {} is used twice", p.id);
        }
        if p.attempts == 0 || p.timeout_secs == 0 {
            bail!(
                "probe {}: attempts and timeout_secs must be at least 1",
                p.id
            );
        }
    }
    if f.probes.is_empty() {
        bail!("the probe file defines no probes");
    }
    Ok((f, sha256_hex(&raw)))
}

enum Attempt {
    Ok(u128),
    Bad(String),
    Unknown(String),
}

fn attempt(p: &Probe, dir: &Path) -> Attempt {
    // A file of its own: what an earlier attempt left running can still
    // write into that one's.
    let out = tempfile::Builder::new().prefix("probe").tempfile_in(dir);
    let Some((file, out)) = out.ok().and_then(|f| Some((f.reopen().ok()?, f))) else {
        return Attempt::Unknown("could not create an output file".into());
    };
    let start = Instant::now();
    let mut command = crate::runner::shell_command(&p.command);
    command
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::null());
    let (mut child, group) = match crate::runner::Group::spawn(&mut command) {
        Ok(c) => c,
        Err(e) => return Attempt::Unknown(format!("could not start: {e}")),
    };
    let ended = child.wait_timeout(Duration::from_secs(p.timeout_secs));
    crate::interrupt::park_if_interrupted();
    let status = match ended {
        Ok(Some(s)) => s,
        not_ended => {
            group.kill(&mut child);
            return Attempt::Unknown(match not_ended {
                Err(e) => format!("wait failed: {e}"),
                _ => format!("timed out after {} s", p.timeout_secs),
            });
        }
    };
    let ms = start.elapsed().as_millis();
    let Some(code) = status.code() else {
        return Attempt::Unknown("terminated by a signal".into());
    };
    if code != p.expect_exit {
        return Attempt::Bad(format!("exited {code}, expected {}", p.expect_exit));
    }
    if let Some(want) = &p.expect_output {
        let got = std::fs::read(out.path()).unwrap_or_default();
        if !String::from_utf8_lossy(&got).contains(want.as_str()) {
            return Attempt::Bad(format!("output does not contain {want:?}"));
        }
    }
    Attempt::Ok(ms)
}

pub fn run_probes(file: &ProbeFile, digest: &str, path: &Path) -> Result<AcceptanceReport> {
    let dir = tempfile::tempdir()?;
    let _cleanup =
        crate::interrupt::register(crate::interrupt::Cleanup::Tree(dir.path().to_path_buf()));
    let mut checks = Vec::new();
    for p in &file.probes {
        let mut ok = 0usize;
        let mut bad = Vec::new();
        let mut unknown = Vec::new();
        let mut ms = Vec::new();
        for _ in 0..p.attempts {
            match attempt(p, dir.path()) {
                Attempt::Ok(t) => {
                    ok += 1;
                    ms.push(t as f64);
                }
                Attempt::Bad(r) => bad.push(r),
                Attempt::Unknown(r) => unknown.push(r),
            }
        }
        let mut c = Check::new(
            format!("infra.probe.{}", p.id),
            p.description
                .clone()
                .unwrap_or_else(|| format!("Health probe `{}`", p.id)),
            EvidenceKind::Observed,
        )
        .measure("attempts", p.attempts as f64)
        .measure("succeeded", ok as f64)
        .attr("command_sha256", sha256_hex(p.command.as_bytes()));
        if let Some(max) = ms.iter().copied().reduce(f64::max) {
            c = c.measure("max_ms", max);
        }
        for r in bad.iter().chain(unknown.iter()).take(3) {
            c = c.reason(r.clone());
        }
        c = if !bad.is_empty() {
            c.verdict(CheckVerdict::Fail)
        } else if !unknown.is_empty() {
            c.verdict(CheckVerdict::Inconclusive)
        } else {
            c.verdict(CheckVerdict::Pass)
        };
        checks.push(c);
    }
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Infrastructure,
            name: match &file.target.environment {
                Some(e) => format!("{}@{e}", file.target.name),
                None => file.target.name.clone(),
            },
            version: file.target.version.clone(),
            digest: None,
        },
        checks,
    );
    report.sources.push(SourceRef {
        kind: "probes".into(),
        path: path.to_string_lossy().into_owned(),
        digest: format!("sha256:{digest}"),
    });
    report.limitations = vec![
        "Probes show the target answered as expected at the time they ran; they are not a guarantee of availability".into(),
    ];
    report.refresh_verdict();
    Ok(report)
}
