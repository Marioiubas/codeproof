use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// Represents changed line ranges per relative file path extracted from a unified git diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffScope {
    pub base_ref: String,
    pub changed_lines: BTreeMap<String, Vec<(usize, usize)>>,
}

impl DiffScope {
    /// Returns true if `rel_path` has any changed lines in this diff.
    pub fn touches_file(&self, rel_path: &str) -> bool {
        self.changed_lines
            .get(rel_path)
            .is_some_and(|ranges| !ranges.is_empty())
    }

    /// Returns true if 1-based `line` in `rel_path` falls inside any changed hunk.
    pub fn touches_line(&self, rel_path: &str, line: usize) -> bool {
        self.changed_lines
            .get(rel_path)
            .is_some_and(|ranges| ranges.iter().any(|&(s, e)| line >= s && line <= e))
    }

    /// Total count of changed files tracked in this scope.
    pub fn file_count(&self) -> usize {
        self.changed_lines.len()
    }
}

/// Computes changed line ranges in `root` relative to `base_ref` using `git diff`.
pub fn compute_diff_scope(root: &Path, base_ref: &str) -> Result<DiffScope> {
    let base_commit = crate::git::resolve_commit(root, base_ref)?;
    let output = crate::git::hardened_git(root)
        .args([
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &base_commit,
            "--",
        ])
        .output()
        .with_context(|| format!("Failed to invoke `git diff {base_ref}`"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "`git diff {}` failed (exit {:?}): {}",
            base_ref,
            output.status.code(),
            stderr.trim()
        );
    }

    let diff_text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_unified_diff(base_ref, &diff_text))
}

/// Parses standard unified diff output (`+++ b/...` and `@@ ... +start,count @@`) into a `DiffScope`.
pub fn parse_unified_diff(base_ref: &str, diff_text: &str) -> DiffScope {
    let mut changed_lines: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    let mut current_file: Option<String> = None;

    for line in diff_text.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let trimmed = rest.trim();
            if trimmed == "/dev/null" {
                current_file = None;
            } else {
                let rel = trimmed
                    .strip_prefix("b/")
                    .unwrap_or(trimmed)
                    .replace('\\', "/");
                current_file = Some(rel);
            }
            continue;
        }

        if line.starts_with("@@ ")
            && let Some(ref file) = current_file
            && let Some(range) = parse_hunk_new_range(line)
        {
            changed_lines.entry(file.clone()).or_default().push(range);
        }
    }

    DiffScope {
        base_ref: base_ref.to_string(),
        changed_lines,
    }
}

fn parse_hunk_new_range(header: &str) -> Option<(usize, usize)> {
    // Format: @@ -old_start[,old_count] +new_start[,new_count] @@...
    let after_at = header.strip_prefix("@@ ")?;
    let end_at = after_at.find(" @@")?;
    let coords = &after_at[..end_at];
    let plus_part = coords
        .split_whitespace()
        .find(|part| part.starts_with('+'))?
        .strip_prefix('+')?;

    let (start_str, count_str) = match plus_part.split_once(',') {
        Some((s, c)) => (s, Some(c)),
        None => (plus_part, None),
    };

    let start: usize = start_str.parse().ok()?;
    let count: usize = match count_str {
        Some(c) => c.parse().ok()?,
        None => 1,
    };

    if count == 0 {
        // Deletion-only hunk: anchor to the start line.
        Some((start.max(1), start.max(1)))
    } else {
        Some((start, start + count - 1))
    }
}
