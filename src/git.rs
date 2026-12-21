//! Hardened `git` invocation for repositories CodeProof does not trust.
//!
//! The repository under verification controls its own `.git/config` and
//! `.gitattributes`. Running plain `git status` or `git diff` there can execute
//! repository-chosen commands: `core.fsmonitor`, clean/smudge/process filter
//! drivers, external diff and textconv drivers, hooks, and lazy-fetch remote
//! helpers. Every git call CodeProof makes goes through [`hardened_git`], which
//! neutralises each of those before git runs.

use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command;

/// Config overrides applied to every git invocation.
const BASE_OVERRIDES: &[&str] = &[
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.pager=cat",
    "protocol.allow=never",
    "diff.external=",
    "core.quotePath=false",
];

/// Builds a `git` command for `root` with repository-controlled execution hooks disabled.
///
/// Filter drivers are overridden through `GIT_CONFIG_COUNT` /
/// `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, not `-c key=value`: `-c`
/// splits at the first `=`, so a driver whose name contains one
/// (`filter.x=y.clean`, selected by `filter=x=y` in `.gitattributes`) would
/// be overridden under the wrong key and still run (1.0.0-rc.1 audit).
pub fn hardened_git(root: &Path) -> Command {
    let mut cmd = base_command(root);
    let overrides = filter_overrides(&configured_filter_drivers(root));
    cmd.env("GIT_CONFIG_COUNT", overrides.len().to_string());
    for (i, (key, value)) in overrides.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key)
            .env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    cmd
}

/// The `(key, value)` pairs that disable every named filter driver.
fn filter_overrides(names: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for name in names {
        for key in ["clean", "smudge", "process"] {
            out.push((format!("filter.{name}.{key}"), String::new()));
        }
        out.push((format!("filter.{name}.required"), "false".to_string()));
    }
    out
}

fn base_command(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root);
    for var in [
        "GIT_EXTERNAL_DIFF",
        "GIT_ASKPASS",
        "SSH_ASKPASS",
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_PAGER",
        "GIT_EDITOR",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    for o in BASE_OVERRIDES {
        cmd.arg("-c").arg(o);
    }
    cmd
}

/// Lists every filter driver name configured in any scope visible from `root`.
///
/// `git config` only reads configuration; it never runs filters, hooks or
/// fsmonitor, so it is safe to call before the overrides exist.
fn configured_filter_drivers(root: &Path) -> Vec<String> {
    let Ok(out) = base_command(root)
        .args([
            "config",
            "-z",
            "--includes",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|smudge|process|required)$",
        ])
        .output()
    else {
        return Vec::new();
    };
    // NUL-separated: a subsection name may hold any byte but NUL and newline.
    let mut names: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter_map(|key| {
            let rest = key.trim_matches('\n').strip_prefix("filter.")?;
            let (name, _) = rest.rsplit_once('.')?;
            Some(name.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Resolves a user- or agent-supplied ref to a full commit id.
///
/// Refuses anything git could read as an option, so a value such as
/// `--output=/path` can never reach `git diff` as a flag.
pub fn resolve_commit(root: &Path, reference: &str) -> Result<String> {
    let reference = reference.trim();
    if reference.is_empty()
        || reference.starts_with('-')
        || reference
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        anyhow::bail!(
            "Invalid git ref {reference:?}: refs must not be empty, contain whitespace, or start with '-'"
        );
    }
    let output = hardened_git(root)
        .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
        .arg(format!("{reference}^{{commit}}"))
        .output()
        .with_context(|| format!("Failed to invoke `git rev-parse {reference}`"))?;
    let id = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() || id.is_empty() {
        anyhow::bail!("Git ref {reference:?} does not name a commit in this repository");
    }
    if !id.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("Unexpected output resolving git ref {reference:?}");
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_option_like_refs() {
        let dir = std::env::temp_dir();
        for bad in ["--output=/tmp/x", "-p", "", "main ; rm", "a\nb"] {
            assert!(
                resolve_commit(&dir, bad).is_err(),
                "{bad:?} must be refused"
            );
        }
    }
}
