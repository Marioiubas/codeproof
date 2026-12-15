//! Fleet reports (v0.32): one view over many repositories' stored reports.
//!
//! `codeproof fleet report --repos repos.txt` reads a list of repositories,
//! one per line as `<name> <directory>` (blank lines and `#` comments are
//! skipped; a relative directory is relative to the list file). Every
//! `*.json` file in a directory that loads as a verification or acceptance
//! report is one point in that repository's history, ordered by its
//! `generated_at`. Files that are not reports are counted and named, never
//! silently dropped.
//!
//! For each repository the report gives the latest verdict, the verdict
//! history (oldest first), the latest pass rate of checks, its change
//! since the previous report, and the latest report's integrity. The fleet
//! summary counts repositories by latest verdict; a repository with no
//! report is `inconclusive`, not missing.

use crate::accept::evidence::{AcceptanceReport, CheckVerdict, Integrity, load_report_checked};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "codeproof-fleet/1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub generated_at: String,
    pub file: String,
    pub verdict: CheckVerdict,
    pub checks: usize,
    pub passed: usize,
    /// Passed checks over all checks, or none when there are no checks.
    pub pass_rate: Option<f64>,
    pub integrity: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoSummary {
    pub name: String,
    pub directory: String,
    pub latest: Option<Point>,
    /// Verdicts, oldest first.
    pub trend: Vec<CheckVerdict>,
    /// Latest pass rate minus the previous report's.
    pub pass_rate_change: Option<f64>,
    pub history: Vec<Point>,
    /// Files that are not reports, with why.
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FleetReport {
    pub schema: String,
    pub generated_at: String,
    pub repositories: Vec<RepoSummary>,
    /// Repositories by latest verdict (`pass`, `fail`, `inconclusive`, `info`).
    pub summary: BTreeMap<String, usize>,
}

fn verdict_label(v: CheckVerdict) -> &'static str {
    match v {
        CheckVerdict::Pass => "pass",
        CheckVerdict::Fail => "fail",
        CheckVerdict::Inconclusive => "inconclusive",
        CheckVerdict::Info => "info",
    }
}

fn point(file: &Path, r: &AcceptanceReport, integrity: Integrity) -> Point {
    let checks = r.checks.len();
    let passed = r
        .checks
        .iter()
        .filter(|c| c.verdict == CheckVerdict::Pass)
        .count();
    Point {
        generated_at: r.generated_at.to_string(),
        file: file.display().to_string(),
        verdict: r.verdict,
        checks,
        passed,
        pass_rate: (checks > 0).then(|| passed as f64 / checks as f64),
        integrity: integrity.label().into(),
    }
}

/// Parses `repos.txt`.
pub fn read_repo_list(path: &Path) -> Result<Vec<(String, PathBuf)>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, dir)) = line.split_once(char::is_whitespace) else {
            bail!(
                "{}:{}: expected `<name> <directory>`",
                path.display(),
                i + 1
            );
        };
        if !names.insert(name.to_string()) {
            bail!(
                "{}:{}: repository {name} is listed twice",
                path.display(),
                i + 1
            );
        }
        let dir = PathBuf::from(dir.trim());
        out.push((
            name.to_string(),
            if dir.is_absolute() {
                dir
            } else {
                base.join(dir)
            },
        ));
    }
    if out.is_empty() {
        bail!("{} lists no repositories", path.display());
    }
    Ok(out)
}

pub fn summarize_repo(name: &str, dir: &Path) -> Result<RepoSummary> {
    let mut history = Vec::new();
    let mut skipped = Vec::new();
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json") && p.is_file())
            .collect(),
        Err(e) => {
            skipped.push(format!("{}: {e}", dir.display()));
            Vec::new()
        }
    };
    files.sort();
    for f in files {
        match load_report_checked(&f, None) {
            Ok((r, i)) => history.push((r.generated_at, point(&f, &r, i.integrity))),
            Err(e) => skipped.push(format!("{}: {e:#}", f.display())),
        }
    }
    history.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.file.cmp(&b.1.file)));
    let history: Vec<Point> = history.into_iter().map(|(_, p)| p).collect();
    let latest = history.last().cloned();
    let pass_rate_change = match history.len() {
        n if n >= 2 => match (history[n - 1].pass_rate, history[n - 2].pass_rate) {
            (Some(a), Some(b)) => Some(a - b),
            _ => None,
        },
        _ => None,
    };
    Ok(RepoSummary {
        name: name.into(),
        directory: dir.display().to_string(),
        latest,
        trend: history.iter().map(|p| p.verdict).collect(),
        pass_rate_change,
        history,
        skipped,
    })
}

pub fn fleet_report(list: &Path) -> Result<FleetReport> {
    let mut repositories = Vec::new();
    let mut summary: BTreeMap<String, usize> = BTreeMap::new();
    for (name, dir) in read_repo_list(list)? {
        let s = summarize_repo(&name, &dir)?;
        let v = s
            .latest
            .as_ref()
            .map_or(CheckVerdict::Inconclusive, |p| p.verdict);
        *summary.entry(verdict_label(v).into()).or_default() += 1;
        repositories.push(s);
    }
    Ok(FleetReport {
        schema: SCHEMA.into(),
        generated_at: jiff::Timestamp::now().to_string(),
        repositories,
        summary,
    })
}

/// A Markdown table, one row per repository.
pub fn render_markdown(f: &FleetReport) -> String {
    let mark = |v: CheckVerdict| match v {
        CheckVerdict::Pass => "P",
        CheckVerdict::Fail => "F",
        CheckVerdict::Inconclusive => "?",
        CheckVerdict::Info => "i",
    };
    let mut s = String::from(
        "| Repository | Latest | Pass rate | Change | Integrity | Trend (oldest first) |\n|---|---|---|---|---|---|\n",
    );
    for r in &f.repositories {
        let (latest, rate, integrity) = match &r.latest {
            Some(p) => (
                verdict_label(p.verdict).to_uppercase(),
                p.pass_rate
                    .map_or("-".into(), |x| format!("{:.1}%", x * 100.0)),
                p.integrity.clone(),
            ),
            None => ("NO REPORT".into(), "-".into(), "-".into()),
        };
        let change = r
            .pass_rate_change
            .map_or("-".into(), |d| format!("{:+.1} pp", d * 100.0));
        let trend: String = r.trend.iter().map(|v| mark(*v)).collect();
        s.push_str(&format!(
            "| {} | {latest} | {rate} | {change} | {integrity} | `{trend}` |\n",
            r.name.replace('|', "\\|")
        ));
    }
    s.push_str(&format!(
        "\n{} repositories: {}\n",
        f.repositories.len(),
        f.summary
            .iter()
            .map(|(k, v)| format!("{v} {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    s
}
