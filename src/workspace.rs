//! Monorepo workspaces: `[workspace] members = [...]` in a root
//! `codeproof.toml`.
//!
//! Each member is a project with its own `codeproof.toml` (thresholds,
//! requirements, test command) and is verified on its own, writing its own
//! `.codeproof/report.json`. The workspace report aggregates the members'
//! verdicts: it fails when any member fails, is inconclusive when any
//! member is, and passes only when every verified member passed.
//!
//! `verify --affected <base>` verifies only the members a change affects:
//! those with a changed file under them, and, through `depends_on`, every
//! member that depends on one of those, transitively.

use crate::config::WorkspaceConfig;
use crate::model::Verdict;
use crate::verifier::{VerifyOptions, verify_project};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

/// Schema version of [`WorkspaceReport`].
pub const WORKSPACE_REPORT_SCHEMA: &str = "1.0";

/// One member's outcome.
#[derive(Debug, Clone, Serialize)]
pub struct MemberOutcome {
    pub member: String,
    /// Why this member was verified or skipped.
    pub reason: String,
    /// `None` when the member was not affected and so not verified.
    pub verdict: Option<Verdict>,
    pub tests: usize,
    pub findings: usize,
    pub requirements: usize,
}

/// The aggregate report of a workspace verification.
#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceReport {
    pub schema_version: String,
    pub verdict: Verdict,
    /// The base the affected members were computed against, if any.
    pub affected_base: Option<String>,
    pub changed_files: usize,
    pub members: Vec<MemberOutcome>,
}

/// Checks a workspace's members and dependency edges.
pub fn validate(root: &Path, ws: &WorkspaceConfig) -> Result<()> {
    if ws.members.is_empty() {
        anyhow::bail!("[workspace] members is empty");
    }
    let mut seen = BTreeSet::new();
    for m in &ws.members {
        let path = Path::new(m);
        // Members are plain relative paths inside the workspace: never
        // absolute, never through `..`, never the root itself.
        if m.trim().is_empty()
            || path.is_absolute()
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            anyhow::bail!(
                "[workspace] member `{}` must be a relative path inside the workspace",
                crate::term::sanitize(m)
            );
        }
        if !seen.insert(m.trim_end_matches('/')) {
            anyhow::bail!(
                "[workspace] member `{}` is listed twice",
                crate::term::sanitize(m)
            );
        }
        let dir = root.join(path);
        let meta = std::fs::symlink_metadata(&dir).with_context(|| {
            format!(
                "[workspace] member `{}` does not exist",
                crate::term::sanitize(m)
            )
        })?;
        if !meta.is_dir() {
            anyhow::bail!(
                "[workspace] member `{}` is not a directory (a symlink?)",
                crate::term::sanitize(m)
            );
        }
    }
    for (from, tos) in &ws.depends_on {
        for name in std::iter::once(from).chain(tos) {
            if !seen.contains(name.trim_end_matches('/')) {
                anyhow::bail!(
                    "[workspace.depends_on] names `{}`, which is not a member",
                    crate::term::sanitize(name)
                );
            }
        }
    }
    Ok(())
}

/// Members affected by `changed` paths (relative to the workspace root),
/// with the reason each one is affected.
pub fn affected_members(ws: &WorkspaceConfig, changed: &[String]) -> BTreeMap<String, String> {
    let norm = |m: &str| m.trim_end_matches('/').to_string();
    let mut affected: BTreeMap<String, String> = BTreeMap::new();
    for m in &ws.members {
        let prefix = format!("{}/", norm(m));
        if let Some(f) = changed.iter().find(|f| f.starts_with(&prefix)) {
            affected.insert(norm(m), format!("changed: {}", crate::term::sanitize(f)));
        }
    }
    // Dependents of an affected member are affected, transitively.
    loop {
        let mut grew = false;
        for (from, tos) in &ws.depends_on {
            let from = norm(from);
            if affected.contains_key(&from) {
                continue;
            }
            if let Some(dep) = tos
                .iter()
                .map(|t| norm(t))
                .find(|t| affected.contains_key(t))
            {
                affected.insert(from, format!("depends on {dep}"));
                grew = true;
            }
        }
        if !grew {
            return affected;
        }
    }
}

/// Verifies every member (or, with `affected_base`, every affected member)
/// with `template`'s options, each at its own root with its own config.
pub fn verify_workspace(
    root: &Path,
    ws: &WorkspaceConfig,
    template: &VerifyOptions,
    affected_base: Option<&str>,
) -> Result<WorkspaceReport> {
    validate(root, ws)?;
    let (selected, changed_files) = match affected_base {
        Some(base) => {
            let changed = crate::git_diff::changed_files(root, base)?;
            (Some(affected_members(ws, &changed)), changed.len())
        }
        None => (None, 0),
    };
    let mut members = Vec::new();
    for m in &ws.members {
        let name = m.trim_end_matches('/').to_string();
        let reason = match &selected {
            None => "member".to_string(),
            Some(sel) => match sel.get(&name) {
                Some(r) => r.clone(),
                None => {
                    members.push(MemberOutcome {
                        member: name,
                        reason: "not affected".to_string(),
                        verdict: None,
                        tests: 0,
                        findings: 0,
                        requirements: 0,
                    });
                    continue;
                }
            },
        };
        let mut opts = template.clone();
        opts.root = root.join(&name);
        opts.config_path = None;
        let report = verify_project(&opts)
            .with_context(|| format!("verifying workspace member `{name}`"))?;
        members.push(MemberOutcome {
            member: name,
            reason,
            verdict: Some(report.verdict),
            tests: report.test_cases_found,
            findings: report.findings.len(),
            requirements: report.requirements.len(),
        });
    }
    let verdicts: Vec<Verdict> = members.iter().filter_map(|m| m.verdict).collect();
    let verdict = if verdicts.contains(&Verdict::Fail) {
        Verdict::Fail
    } else if verdicts.contains(&Verdict::Inconclusive) {
        Verdict::Inconclusive
    } else {
        // Every verified member passed; when a change affects no member,
        // there is nothing whose acceptance could have changed.
        Verdict::Pass
    };
    Ok(WorkspaceReport {
        schema_version: WORKSPACE_REPORT_SCHEMA.to_string(),
        verdict,
        affected_base: affected_base.map(crate::term::sanitize),
        changed_files,
        members,
    })
}

/// Renders a workspace report as a Markdown/terminal table.
pub fn render_workspace(report: &WorkspaceReport) -> String {
    let mut out = format!("Workspace verdict: {}\n", report.verdict.label());
    if let Some(base) = &report.affected_base {
        out.push_str(&format!(
            "Affected members against {base} ({} changed file(s))\n",
            report.changed_files
        ));
    }
    out.push_str("\n| Member | Verdict | Tests | Findings | Requirements | Why |\n");
    out.push_str("|---|---|---:|---:|---:|---|\n");
    for m in &report.members {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            crate::term::sanitize(&m.member),
            m.verdict.map_or("skipped", |v| v.label()),
            m.tests,
            m.findings,
            m.requirements,
            m.reason
        ));
    }
    out
}
