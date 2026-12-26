use crate::git::OpenIndex;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Represents changed line ranges per relative file path extracted from a unified git diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffScope {
    pub base_ref: String,
    pub changed_lines: BTreeMap<String, Vec<(usize, usize)>>,
}

impl DiffScope {
    /// Returns true if `rel_path` has any changed lines in this diff.
    pub fn touches_file(&self, rel_path: &str) -> bool {
        self.ranges(rel_path).is_some_and(|r| !r.is_empty())
    }

    /// The changed lines of `rel_path`: its own, or those of the changed
    /// submodule it lies in (whose files git does not list).
    fn ranges(&self, rel_path: &str) -> Option<&Vec<(usize, usize)>> {
        let mut path = rel_path;
        loop {
            if let Some(r) = self.changed_lines.get(path) {
                return Some(r);
            }
            path = path.rsplit_once('/')?.0;
        }
    }

    /// Returns true if 1-based `line` in `rel_path` falls inside any changed hunk.
    pub fn touches_line(&self, rel_path: &str, line: usize) -> bool {
        self.ranges(rel_path)
            .is_some_and(|ranges| ranges.iter().any(|&(s, e)| line >= s && line <= e))
    }

    /// Total count of changed files tracked in this scope.
    pub fn file_count(&self) -> usize {
        self.changed_lines.len()
    }
}

/// Computes changed line ranges in `root` relative to `base_ref` using `git diff`.
pub fn compute_diff_scope(root: &Path, base_ref: &str) -> Result<DiffScope> {
    let base_commit = crate::git::resolve_base(root, base_ref)?;
    let index = open_index(root)?;
    let mut git = crate::git::hardened_git(root);
    index.use_in(&mut git);
    let output = git
        .args([
            "diff",
            // Paths relative to the project root, not the git toplevel, so they
            // match scanned files when the project is a subdirectory.
            "--relative",
            // Neutralise diff.mnemonicPrefix / diff.noprefix from any config scope.
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--submodule=short",
            crate::git::IGNORE_SUBMODULE_TREES,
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
    let mut scope = parse_unified_diff(base_ref, &diff_text);
    // A changed path the hunks say nothing about is changed as a whole: it
    // must not drop out of scope because git printed no `@@` line for it.
    // That is a new and untracked file, a submodule, and any file git calls
    // binary: `-diff` in the change's own `.gitattributes`, or one NUL byte,
    // is enough for "Binary files differ". Only a changed mode is no change.
    let same_content = mode_only_changes(root, &base_commit, &index)?;
    for file in changed_files(root, base_ref)? {
        if !same_content.contains(&file) && std::fs::symlink_metadata(root.join(&file)).is_ok() {
            scope
                .changed_lines
                .entry(file)
                .or_insert_with(|| vec![(1, usize::MAX)]);
        }
    }
    Ok(scope)
}

/// The index without the marks (`--assume-unchanged`, `--skip-worktree`) that
/// tell git not to look at a file: an edit of one was not in the change, and
/// its findings were called old ones.
fn open_index(root: &Path) -> Result<OpenIndex> {
    let top = crate::git::top_and_prefix(root).map(|(top, _)| top);
    OpenIndex::new(top.as_deref().unwrap_or(root))
}

/// The changed files (relative to `root`) whose content is the same: git
/// counts no added and no deleted line, and not `-` as for a binary file.
fn mode_only_changes(
    root: &Path,
    base_commit: &str,
    index: &OpenIndex,
) -> Result<std::collections::BTreeSet<String>> {
    let mut git = crate::git::hardened_git(root);
    index.use_in(&mut git);
    let output = git
        .args([
            "diff",
            "--relative",
            "--numstat",
            "--no-renames",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            crate::git::IGNORE_SUBMODULE_TREES,
            base_commit,
            "--",
        ])
        .output()
        .context("Failed to invoke `git diff --numstat`")?;
    if !output.status.success() {
        anyhow::bail!(
            "`git diff --numstat` failed (exit {:?}): {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output
        .stdout
        .split(|b| *b == 0)
        .filter_map(|l| l.strip_prefix(b"0\t0\t"))
        .map(|p| String::from_utf8_lossy(p).replace('\\', "/"))
        .collect())
}

/// Undoes git's C-style quoting (`"b/caf\\303\\251.py"`). Unquoted paths are returned as-is.
fn unquote_c_path(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.to_string();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 >= bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let c = bytes[i + 1];
        let octal = |b: u8| (b'0'..=b'7').contains(&b);
        if octal(c) && i + 3 < bytes.len() && octal(bytes[i + 2]) && octal(bytes[i + 3]) {
            let v = (c - b'0') as u32 * 64
                + (bytes[i + 2] - b'0') as u32 * 8
                + (bytes[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
            continue;
        }
        out.push(match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'a' => 0x07,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'v' => 0x0b,
            b'r' => b'\r',
            other => other,
        });
        i += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses standard unified diff output (`+++ b/...` and `@@ ... +start,count @@`) into a `DiffScope`.
pub fn parse_unified_diff(base_ref: &str, diff_text: &str) -> DiffScope {
    let mut changed_lines: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    let mut current_file: Option<String> = None;

    // Lines left in the current hunk (old side, new side). Hunk bodies are
    // skipped by their stated length: an added source line `++ b/x.py`
    // prints as `+++ b/x.py` and would otherwise read as a file header.
    let (mut old_left, mut new_left) = (0usize, 0usize);
    for line in diff_text.split('\n') {
        if old_left > 0 || new_left > 0 {
            match line.as_bytes().first() {
                Some(b'+') => new_left = new_left.saturating_sub(1),
                Some(b'-') => old_left = old_left.saturating_sub(1),
                Some(b'\\') => {}
                _ => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ ") {
            let trimmed = rest.trim();
            if trimmed == "/dev/null" {
                current_file = None;
            } else {
                let unquoted = unquote_c_path(trimmed);
                let trimmed = unquoted.as_str();
                let rel = trimmed
                    .strip_prefix("b/")
                    .unwrap_or(trimmed)
                    .replace('\\', "/");
                current_file = Some(rel);
            }
            continue;
        }

        if line.starts_with("@@ ") {
            (old_left, new_left) = hunk_lengths(line);
            if let Some(ref file) = current_file
                && let Some(range) = parse_hunk_new_range(line)
            {
                changed_lines.entry(file.clone()).or_default().push(range);
            }
        }
    }

    DiffScope {
        base_ref: base_ref.to_string(),
        changed_lines,
    }
}

/// The line counts a hunk header states for its old and new side.
fn hunk_lengths(header: &str) -> (usize, usize) {
    let mut counts =
        header
            .split_whitespace()
            .skip(1)
            .take(2)
            .map(|part| match part.split_once(',') {
                Some((_, c)) => c.parse().unwrap_or(0),
                None => 1,
            });
    (counts.next().unwrap_or(0), counts.next().unwrap_or(0))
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

/// Every path (relative to `root`) that differs between `base_ref` and the
/// working tree: modified, added, deleted, both sides of a rename, and
/// untracked files that are not ignored.
pub fn changed_files(root: &Path, base_ref: &str) -> Result<Vec<String>> {
    let mut files = changed_in(root, base_ref, "--relative")?;
    files.extend(crate::git::dirty_submodules(root)?);
    Ok(files.into_iter().collect())
}

/// Every path that differs, as in [`changed_files`], in the repository that
/// `root` lies in but not below `root`; relative to the top of it.
pub fn changed_files_outside(root: &Path, base_ref: &str) -> Result<Vec<String>> {
    let Some((top, below)) = crate::git::top_and_prefix(root) else {
        return Ok(Vec::new());
    };
    if below.is_empty() {
        return Ok(Vec::new());
    }
    let mut files = changed_in(&top, base_ref, "--no-relative")?;
    files.extend(crate::git::dirty_submodules(&top)?);
    Ok(files
        .into_iter()
        .filter(|f| !f.starts_with(&below))
        .collect())
}

fn changed_in(
    root: &Path,
    base_ref: &str,
    relative: &str,
) -> Result<std::collections::BTreeSet<String>> {
    let base_commit = crate::git::resolve_base(root, base_ref)?;
    let index = open_index(root)?;
    let mut files = std::collections::BTreeSet::new();
    for args in [
        vec![
            "diff",
            relative,
            "--name-only",
            "--no-renames",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            crate::git::IGNORE_SUBMODULE_TREES,
            base_commit.as_str(),
            "--",
        ],
        vec!["ls-files", "-z", "--others", "--exclude-standard"],
    ] {
        let mut git = crate::git::hardened_git(root);
        index.use_in(&mut git);
        let output = git
            .args(&args)
            .output()
            .with_context(|| format!("Failed to invoke `git {}`", args[0]))?;
        if !output.status.success() {
            anyhow::bail!(
                "`git {}` against {} failed (exit {:?}): {}",
                args[0],
                base_ref,
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        for path in output.stdout.split(|b| *b == 0) {
            if !path.is_empty() {
                let path = String::from_utf8_lossy(path).replace('\\', "/");
                // `nested/`: an untracked repository, listed as one entry.
                files.insert(path.trim_end_matches('/').to_string());
            }
        }
    }
    Ok(files)
}

/// The files that changed submodules held at the base of a change.
#[derive(Debug, Default)]
pub struct SubmodulesBefore {
    /// Path (relative to the project root) and content.
    pub files: Vec<(String, Vec<u8>)>,
    /// Submodules whose files git could not give: removed by the change, or
    /// fetched without the commit the base names.
    pub unreadable: Vec<String>,
    /// Submodules that are still part of the project and not checked out, as
    /// in a CI clone: their files are missing now, too.
    pub absent: Vec<String>,
}

/// Reads, for each submodule of `commit` that is among the `changed` paths,
/// the files it had there that are `wanted`.
pub fn changed_submodules(
    root: &Path,
    commit: &str,
    changed: &std::collections::BTreeSet<String>,
    wanted: impl Fn(&str) -> bool,
) -> Result<SubmodulesBefore> {
    let mut before = SubmodulesBefore::default();
    let (_, links) = tree_entries(crate::git::hardened_git(root), commit)
        .with_context(|| format!("Failed to list the files of {commit}"))?;
    let mut pending: Vec<(String, String, PathBuf, usize)> = links
        .into_iter()
        .filter(|(path, _)| changed.contains(path))
        .map(|(path, at)| (path, at, root.to_path_buf(), 0))
        .collect();
    while let Some((path, at, parent, depth)) = pending.pop() {
        let dir = root.join(&path);
        if !crate::git::is_own_work_tree(&dir) && is_submodule(root, &parent, &dir) {
            before.absent.push(path);
            continue;
        }
        let entries = (depth < MAX_NESTED_SUBMODULES && crate::git::is_own_work_tree(&dir))
            .then(|| tree_entries(crate::git::hardened_git_in_submodule(&dir), &at))
            .flatten();
        let Some((files, links)) = entries else {
            before.unreadable.push(path);
            continue;
        };
        for (file, blob) in files {
            let file = format!("{path}/{file}");
            if !wanted(&file) {
                continue;
            }
            let out = crate::git::hardened_git_in_submodule(&dir)
                .args(["cat-file", "blob", &blob])
                .output()
                .ok()
                .filter(|o| o.status.success());
            match out {
                Some(out) => before.files.push((file, out.stdout)),
                None => {
                    before.unreadable.push(path.clone());
                    break;
                }
            }
        }
        pending.extend(
            links
                .into_iter()
                .map(|(sub, at)| (format!("{path}/{sub}"), at, dir.clone(), depth + 1)),
        );
    }
    before.unreadable.sort();
    before.unreadable.dedup();
    before.absent.sort();
    Ok(before)
}

/// Whether the repository at `parent` still has a submodule at `dir`.
fn is_submodule(root: &Path, parent: &Path, dir: &Path) -> bool {
    let Ok(path) = dir.strip_prefix(parent) else {
        return false;
    };
    let mut git = if parent == root {
        crate::git::hardened_git(root)
    } else {
        crate::git::hardened_git_in_submodule(parent)
    };
    git.args(["ls-files", "--stage", "-z", "--"])
        .arg(path)
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"160000 "))
}

/// How deep submodules may nest for [`changed_submodules`] to follow them.
const MAX_NESTED_SUBMODULES: usize = 8;

/// Path and object of each entry of a tree.
type Entries = Vec<(String, String)>;

/// The files and the submodules in the tree of `commit`, by path. `None`
/// when git does not have it.
fn tree_entries(mut git: std::process::Command, commit: &str) -> Option<(Entries, Entries)> {
    let out = git
        .args(["ls-tree", "-r", "-z", commit])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let (mut files, mut links) = (Vec::new(), Vec::new());
    for entry in out.stdout.split(|b| *b == 0) {
        // `<mode> <type> <object>\t<path>`
        let entry = String::from_utf8_lossy(entry);
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (mode, object) = (meta.next()?, meta.nth(1)?.to_string());
        match mode {
            "160000" => links.push((path.to_string(), object)),
            // A link's blob is its target.
            "120000" => {}
            _ => files.push((path.to_string(), object)),
        }
    }
    Some((files, links))
}
