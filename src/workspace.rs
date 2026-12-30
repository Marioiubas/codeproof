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
//! member that depends on one of those, transitively. A symbolic link that
//! git tracks is such a dependency by itself, or, outside every member, one
//! of all: see [`linked_members`].
//!
//! Nothing outside the members is verified, so source files outside every
//! member (with `--affected`: changed source files outside every member,
//! or a changed root `codeproof.toml`) make a workspace that would pass
//! INCONCLUSIVE instead. Any other changed file outside the members (shared
//! data, a lock file, the settings of a test runner), or outside the
//! workspace, may be read by each of them, so then all are verified; only
//! documentation is not.

use crate::config::WorkspaceConfig;
use crate::model::{EvidenceStatus, Verdict, VerificationReport};
use crate::verifier::{VerifyOptions, verify_project};
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

/// Schema version of [`WorkspaceReport`].
pub const WORKSPACE_REPORT_SCHEMA: &str = "1.0";

/// One member's outcome.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct MemberOutcome {
    pub member: String,
    /// Why this member was verified or skipped.
    pub reason: String,
    /// `None` when the member was not affected and so not verified.
    pub verdict: Option<Verdict>,
    pub tests: usize,
    pub findings: usize,
    pub requirements: usize,
    /// Source files of the member that could not be analysed (1.0.0-rc.2):
    /// their findings are unknown, whatever the counts above say.
    #[serde(default)]
    pub unanalysed: usize,
    /// How many of the requirements are verified; `None` in a report from
    /// before 1.0.0-rc.11, and of a member that was not verified.
    #[serde(default)]
    pub verified: Option<usize>,
    /// Why the verdict is not PASS.
    #[serde(default)]
    pub not_passed: Vec<String>,
    /// What the member's own report says that it does not cover.
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// The aggregate report of a workspace verification.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct WorkspaceReport {
    pub schema_version: String,
    pub verdict: Verdict,
    /// The base the affected members were computed against, if any.
    pub affected_base: Option<String>,
    pub changed_files: usize,
    pub members: Vec<MemberOutcome>,
    /// Source files (or, with `--affected`, changed source files and the
    /// root `codeproof.toml`) outside every member: nothing verified them,
    /// so their presence makes a passing workspace INCONCLUSIVE.
    pub unowned_files: usize,
    /// The first [`UNOWNED_SHOWN`] of them.
    pub unowned: Vec<String>,
}

/// How many unowned files a report names.
pub const UNOWNED_SHOWN: usize = 20;

fn owned_by_member(ws: &WorkspaceConfig, path: &str) -> bool {
    ws.members
        .iter()
        .any(|m| path.starts_with(&format!("{}/", m.trim_end_matches('/'))))
}

/// Whether a change to this file concerns readers alone. By its name and its
/// place: elsewhere a text can be data, such as a prompt that tests read, and
/// `requirements.txt` is one everywhere.
fn is_documentation(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let text = matches!(extension, "md" | "markdown" | "rst" | "adoc" | "asciidoc");
    let known = matches!(
        stem,
        "license" | "licence" | "notice" | "authors" | "readme" | "changelog" | "contributing"
    );
    let for_readers = dir
        .split('/')
        .any(|d| matches!(d, "" | "doc" | "docs" | "documentation" | ".github"));
    text && (known || for_readers) || known && matches!(extension, "" | "txt")
}

/// Refuses a root configuration that says how the root itself is verified:
/// that would apply to nothing, as each member has its own. What is written
/// there counts, not what is found out (a test command, from the files).
/// Only `name` and `exclude`, which says what the search for files outside
/// every member passes over, are used beside `[workspace]`.
pub fn check_root_config(path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let root: toml::Table = toml::from_str(&text)?;
    let project = root.get("project").and_then(|p| p.as_table());
    let in_project = project
        .into_iter()
        .flat_map(|p| p.keys())
        .filter(|k| !matches!(k.as_str(), "name" | "exclude"))
        .map(|k| format!("`[project] {k}`"));
    let tables = root
        .keys()
        .filter(|k| !matches!(k.as_str(), "workspace" | "project"))
        .map(|k| format!("`{k}`"));
    let unused: Vec<String> = in_project
        .chain(tables)
        .map(|k| crate::term::sanitize(&k))
        .collect();
    if unused.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "{} has [workspace], so its own {} would never be used: only the members are verified, each by its own codeproof.toml. Move them there",
        path.display(),
        unused.join(", ")
    )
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
        // Spelled canonically, too: `Path::components` hides `.` and `//`,
        // but `--affected` matches members against git's canonical paths,
        // so `libs/./core` would silently never be affected.
        let canonical = m.strip_suffix('/').unwrap_or(m).split('/').all(|seg| {
            !seg.is_empty() && seg != "." && seg != ".." && seg.trim() == seg && !seg.contains('\\')
        });
        if !canonical
            || m.trim().is_empty()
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
    affected_from(ws, changed, BTreeMap::new())
}

/// The members with a link that leads to one of the `changed` files, or
/// through one, and the reason: `a/rates.json -> ../b/rates.json` reads what
/// is `b`'s, whether or not `depends_on` says so (1.0.0-rc.6 audit). A link
/// to a directory reads all that is in it, further links included.
///
/// And one such link that is in no member, if there is one: any of them can
/// read it there.
fn linked_members(
    root: &Path,
    ws: &WorkspaceConfig,
    changed: &[String],
) -> Result<(BTreeMap<String, String>, Option<String>)> {
    let (mut out, mut unowned) = (BTreeMap::new(), None);
    let links = crate::git::tracked_links(root).context("could not list the links git tracks")?;
    // One that the change adds is not tracked yet, perhaps.
    let added = changed.iter().map(std::path::PathBuf::from);
    let links: BTreeSet<String> = links
        .into_iter()
        .chain(added)
        .filter(|p| std::fs::symlink_metadata(root.join(p)).is_ok_and(|m| m.is_symlink()))
        .map(|p| crate::paths::to_slash(&p))
        .collect();
    if links.is_empty() {
        return Ok((out, unowned));
    }
    let only_documentation = changed.iter().all(|c| is_documentation(c));
    let top = crate::paths::canonicalize(root)?;
    // By each path that a link leads to or through, the links that do.
    let mut leading: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    let changes: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
    let mut found: Vec<(&String, String)> = Vec::new();
    for link in &links {
        for path in leads_to(&top, link) {
            // A changed directory is a submodule.
            if let Some(c) = above(&path).find(|p| changes.contains(p)) {
                found.push((link, c.to_string()));
            }
            leading.entry(path).or_default().push(link);
        }
    }
    // Each path is taken once: its links are all found by then.
    let mut below = |path: &str| -> Vec<&String> {
        let at = above(path).chain([""]);
        at.filter_map(|p| leading.remove(p)).flatten().collect()
    };
    for c in changed {
        found.extend(below(c).into_iter().map(|l| (l, c.clone())));
    }
    // And the links that lead to a place with one of those.
    let mut seen: BTreeSet<&String> = BTreeSet::new();
    let members: BTreeSet<&str> = ws.members.iter().map(|m| m.trim_end_matches('/')).collect();
    while let Some((link, to)) = found.pop() {
        if !seen.insert(link) {
            continue;
        }
        if let Some(m) = above(link).find(|p| members.contains(p)) {
            out.entry(m.to_string()).or_insert_with(|| {
                let (link, to) = (crate::term::sanitize(link), crate::term::sanitize(&to));
                format!("the link {link} leads to a change: {to}")
            });
        } else if !only_documentation && !is_documentation(link) {
            unowned.get_or_insert_with(|| link.clone());
        }
        found.extend(below(link).into_iter().map(|l| (l, to.clone())));
    }
    Ok((out, unowned))
}

/// `a/b/c`, then `a/b`, then `a`.
fn above(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |p| p.rsplit_once('/').map(|(dir, _)| dir))
}

/// Where a link below `top` leads: every other link on the way, and the path
/// at the end, whether or not it is there. Nothing beyond `top`, or where it
/// goes round in circles.
fn leads_to(top: &Path, link: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at: Vec<String> = Vec::new();
    let mut left: Vec<String> = link.rsplit('/').map(str::to_string).collect();
    let mut followed = 0;
    while let Some(name) = left.pop() {
        match name.as_str() {
            "" | "." => continue,
            ".." => {
                if at.pop().is_none() {
                    return out;
                }
                continue;
            }
            _ => at.push(name),
        }
        let path = at.join("/");
        let Ok(target) = std::fs::read_link(top.join(&path)) else {
            continue;
        };
        followed += 1;
        if followed > 40 {
            return out;
        }
        if path != link {
            out.push(path);
        }
        let target = if target.is_absolute() {
            let Ok(inside) = target.strip_prefix(top) else {
                return out;
            };
            at.clear();
            inside.to_path_buf()
        } else {
            at.pop();
            target
        };
        left.extend(
            crate::paths::to_slash(&target)
                .rsplit('/')
                .map(str::to_string),
        );
    }
    out.push(at.join("/"));
    out
}

/// [`affected_members`], starting from those already known to be.
fn affected_from(
    ws: &WorkspaceConfig,
    changed: &[String],
    known: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let norm = |m: &str| m.trim_end_matches('/').to_string();
    let mut affected = known;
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
    let (selected, changed_files, unowned) = match affected_base {
        Some(base) => {
            let changed = crate::git_diff::changed_files(root, base)?;
            // A changed source file no member owns, or a change to the
            // workspace's own config, is a change nothing below verifies.
            let unowned: Vec<String> = changed
                .iter()
                .filter(|f| !owned_by_member(ws, f))
                .filter(|f| {
                    f.as_str() == "codeproof.toml"
                        || crate::language::Language::from_path(Path::new(f.as_str())).is_some()
                })
                .cloned()
                .collect();
            let outside = crate::git_diff::changed_files_outside(root, base)?;
            let (linked, unowned_link) = linked_members(root, ws, &changed)?;
            let shared = changed
                .iter()
                .filter(|f| !owned_by_member(ws, f) && !unowned.contains(f))
                .chain(&outside)
                .find(|f| !is_documentation(f))
                .or(unowned_link.as_ref());
            let mut affected = affected_from(ws, &changed, linked);
            if let Some(f) = shared {
                for m in &ws.members {
                    affected
                        .entry(m.trim_end_matches('/').to_string())
                        .or_insert_with(|| {
                            format!("changed outside every member: {}", crate::term::sanitize(f))
                        });
                }
            }
            (Some(affected), changed.len() + outside.len(), unowned)
        }
        None => {
            let (config, _) =
                crate::config::CodeProofConfig::load(root, template.config_path.as_deref())?;
            // An unreadable file no member owns is unverified too.
            let (files, unreadable) =
                crate::analyzer::collect_source_files_reporting(root, &config)?;
            let unowned = files
                .into_iter()
                .map(|f| f.rel_path)
                .chain(unreadable.into_iter().map(|f| f.rel_path))
                .filter(|p| !owned_by_member(ws, p))
                .collect();
            (None, 0, unowned)
        }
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
                        unanalysed: 0,
                        verified: None,
                        not_passed: Vec::new(),
                        limitations: Vec::new(),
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
            unanalysed: report
                .inconclusive_gates
                .iter()
                .filter(|g| g.contains(": not analysed: "))
                .count(),
            verified: Some(verified_in(&report)),
            not_passed: not_passed(&report),
            limitations: {
                let mut all = crate::limitations::of_report(&report);
                // Its root says nothing of what the member has to show.
                if !opts.root.join("codeproof.toml").is_file() {
                    all.push("It has no `codeproof.toml`: no requirement and no threshold of its own was checked. Add one, or take the member off the list".to_string());
                }
                all
            },
        });
    }
    let verdicts: Vec<Verdict> = members.iter().filter_map(|m| m.verdict).collect();
    let verdict = if verdicts.contains(&Verdict::Fail) {
        Verdict::Fail
    } else if verdicts.contains(&Verdict::Inconclusive) || !unowned.is_empty() {
        Verdict::Inconclusive
    } else {
        // Every verified member passed. A change that affects no member is
        // one of documentation alone.
        Verdict::Pass
    };
    Ok(WorkspaceReport {
        schema_version: WORKSPACE_REPORT_SCHEMA.to_string(),
        verdict,
        affected_base: affected_base.map(crate::term::sanitize),
        changed_files,
        members,
        unowned_files: unowned.len(),
        unowned: unowned
            .iter()
            .take(UNOWNED_SHOWN)
            .map(|p| crate::term::sanitize(p))
            .collect(),
    })
}

fn verified_in(report: &VerificationReport) -> usize {
    let all = report.requirements.iter();
    all.filter(|r| r.status == EvidenceStatus::Verified).count()
}

/// Why a member did not pass: its gates, and what its requirements lack.
fn not_passed(report: &VerificationReport) -> Vec<String> {
    if report.verdict == Verdict::Pass {
        return Vec::new();
    }
    let gates = report.threshold_failures.iter();
    let mut out: Vec<String> = gates.chain(&report.inconclusive_gates).cloned().collect();
    let good = [EvidenceStatus::Verified, EvidenceStatus::NotApplicable];
    let lacking = report.requirements.iter();
    for r in lacking.filter(|r| !good.contains(&r.status)) {
        let why = r
            .reasons
            .first()
            .map_or("no reason is given", |w| w.as_str());
        out.push(format!("{} is {}: {why}", r.id, r.status.label()));
    }
    out
}

/// How many reasons and limitations of a member are shown.
const NOTES_SHOWN: usize = 20;

/// Renders a workspace report as a Markdown/terminal table.
pub fn render_workspace(report: &WorkspaceReport) -> String {
    let mut out = format!("Workspace verdict: {}\n", report.verdict.label());
    if let Some(base) = &report.affected_base {
        out.push_str(&format!(
            "Affected members against {} ({} changed file(s))\n",
            crate::term::md_text(base),
            report.changed_files
        ));
        // Else a base that is the change itself looks like any other pass.
        if report.members.iter().all(|m| m.verdict.is_none()) {
            out.push_str(if report.changed_files == 0 {
                "Nothing was verified: nothing differs from this base. Is it the commit the change started from?\n"
            } else {
                "Nothing was verified: the change affects no member.\n"
            });
        }
    }
    out.push_str(
        "\n| Member | Verdict | Tests | Findings | Requirements verified | Not analysed | Why |\n",
    );
    out.push_str("|---|---|---:|---:|---:|---:|---|\n");
    for m in &report.members {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            crate::term::md_text(&m.member),
            m.verdict.map_or("skipped", |v| v.label()),
            m.tests,
            m.findings,
            match m.verified {
                Some(n) => format!("{n} of {}", m.requirements),
                None => m.requirements.to_string(),
            },
            m.unanalysed,
            crate::term::md_text(&m.reason)
        ));
    }
    for m in &report.members {
        for (what, notes) in [
            ("why it did not pass", &m.not_passed),
            ("limitations", &m.limitations),
        ] {
            if notes.is_empty() {
                continue;
            }
            out.push_str(&format!("\n{}, {what}:\n", crate::term::md_text(&m.member)));
            for note in notes.iter().take(NOTES_SHOWN) {
                out.push_str(&format!("- {}\n", crate::term::md_text(note)));
            }
            if notes.len() > NOTES_SHOWN {
                let more = notes.len() - NOTES_SHOWN;
                out.push_str(&format!("- … and {more} more, in the JSON report\n"));
            }
        }
    }
    if report.unowned_files > 0 {
        out.push_str(&format!(
            "\n{} file(s) outside every member were not verified, so the workspace cannot pass:\n",
            report.unowned_files
        ));
        for p in &report.unowned {
            out.push_str(&format!("- `{}`\n", crate::term::md_inline(p)));
        }
        if report.unowned_files > report.unowned.len() {
            out.push_str(&format!(
                "- … and {} more\n",
                report.unowned_files - report.unowned.len()
            ));
        }
    }
    out
}
