//! The files a decision rests on: keys, keyring, revocation list,
//! transparency log and checkpoint.
//!
//! They belong outside the repository. One that is kept inside it can be
//! rewritten by the very change it is to judge: with an approver key of its
//! own, a change approves itself, and `[protect]` does not help, since that
//! approval covers the key as well (1.0.0-rc.5 audit). So a trust file that
//! the change touches is read as it was before the change, and where that
//! cannot be done the gate does not decide. A new key therefore never
//! approves its own introduction; the old one can.

use crate::paths::PathExt as _;
use anyhow::{Context, Result, bail};
use std::path::{Component, Path, PathBuf};

/// Hands out the trust files of one decision.
pub struct TrustFiles {
    /// The top of the repository under review; without one, that of the
    /// repository each file lies in.
    repo: Option<PathBuf>,
    /// The paths the change touches, from the top of the repository.
    changed: Vec<String>,
    /// What the change is compared with, when that is known.
    base: Option<String>,
    /// Holds the files as they were before the change.
    dir: tempfile::TempDir,
    notes: std::cell::RefCell<Vec<String>>,
}

/// Where a path lies in a repository.
struct Place {
    /// The symbolic links in the repository that it goes through.
    links: Vec<String>,
    /// The file itself, if that is in the repository.
    file: Option<String>,
}

fn within(repo: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(repo).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// `path` without its links, also when it does not exist (any more).
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(mut full) = at.canonical() {
            full.extend(rest.iter().rev());
            return full;
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn place(repo: &Path, path: &Path) -> Result<Place> {
    let absolute = std::path::absolute(path)?;
    let mut links = Vec::new();
    let mut walked = PathBuf::new();
    for part in absolute.components() {
        walked.push(part);
        let Component::Normal(name) = part else {
            continue;
        };
        let is_link = std::fs::symlink_metadata(&walked).is_ok_and(|m| m.file_type().is_symlink());
        if is_link && let Some(parent) = walked.parent().and_then(|p| p.canonical().ok()) {
            links.extend(within(repo, &parent.join(name)));
        }
    }
    Ok(Place {
        links,
        file: within(repo, &resolved(&absolute)),
    })
}

impl TrustFiles {
    pub fn new(
        repo: Option<&Path>,
        changed: Option<&[String]>,
        base: Option<&str>,
    ) -> Result<Self> {
        Ok(Self {
            repo: repo.map(Path::to_path_buf),
            changed: changed.unwrap_or_default().to_vec(),
            base: base.map(str::to_string),
            dir: tempfile::tempdir()?,
            notes: Default::default(),
        })
    }

    /// What was read from before the change, for the operator.
    pub fn notes(&self) -> Vec<String> {
        self.notes.borrow().clone()
    }

    /// Whether the change touches `rel`, or a directory or submodule it is
    /// in. Another spelling of the name is the same file to some systems.
    fn touches(&self, rel: &str) -> bool {
        let rel = rel.to_lowercase();
        self.changed.iter().any(|c| {
            let c = c.trim_start_matches("./").to_lowercase();
            let below = rel.strip_prefix(&c);
            below.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        })
    }

    /// The file in the repository that `path` names, if the change touches
    /// it. An error when only a link to it was touched.
    fn touched(&self, what: &str, path: &Path) -> Result<Option<(PathBuf, String)>> {
        if self.changed.is_empty() {
            return Ok(None);
        }
        let own = || {
            let full = resolved(&std::path::absolute(path).ok()?);
            let dir = full.ancestors().skip(1).find(|d| d.is_dir())?;
            super::gate::repo_toplevel(dir).ok()
        };
        let Some(repo) = self.repo.clone().or_else(own) else {
            return Ok(None);
        };
        let repo = repo.canonical().unwrap_or(repo);
        let at = place(&repo, path)?;
        if let Some(link) = at.links.iter().find(|l| self.touches(l)) {
            bail!(
                "{what} {} is reached through {link}, which the change under review touches: {ADVICE}",
                path.display()
            );
        }
        Ok(at.file.filter(|f| self.touches(f)).map(|f| (repo, f)))
    }

    /// The content of `rel` before the change; None when it was not there.
    fn before(&self, repo: &Path, rel: &str) -> Result<Option<Vec<u8>>> {
        let Some(base) = &self.base else {
            return Ok(None);
        };
        let commit = crate::git::resolve_commit(repo, base)?;
        let git = |args: &[&str]| -> Result<Vec<u8>> {
            let o = crate::git::hardened_git(repo).args(args).output()?;
            if !o.status.success() {
                bail!("git {} failed", args.join(" "));
            }
            Ok(o.stdout)
        };
        // `<mode> <type> <id>` TAB `<path>` NUL
        let listed = git(&["ls-tree", "-z", "--full-tree", &commit, "--", rel])?;
        let listed = String::from_utf8_lossy(&listed).into_owned();
        let entry = listed.split('\0').find_map(|e| {
            let (meta, name) = e.split_once('\t')?;
            (name == rel).then(|| meta.to_string())
        });
        let Some(entry) = entry else { return Ok(None) };
        let mut entry = entry.split(' ');
        match (entry.next(), entry.next(), entry.next()) {
            // Not a link, whose content is a path.
            (Some("100644" | "100755"), Some("blob"), Some(id)) => {
                Ok(Some(git(&["cat-file", "blob", id])?))
            }
            _ => Ok(None),
        }
    }

    /// The file to read for `path`: itself, or a copy of what it was before
    /// the change if the change touches it.
    pub fn file(&self, what: &str, path: &Path) -> Result<PathBuf> {
        // A key in a token or a cloud service is in no repository.
        if crate::signer::SignerRef::parse(path).is_ok_and(|s| s.is_external()) {
            return Ok(path.to_path_buf());
        }
        let Some((repo, rel)) = self.touched(what, path)? else {
            return Ok(path.to_path_buf());
        };
        let Some(content) = self.before(&repo, &rel)? else {
            let why = if self.base.is_some() {
                "is brought in by the change under review, which must not choose what it is judged with"
            } else {
                "is touched by the change under review, and without --diff its earlier version is not known"
            };
            bail!("{what} {} {why}: {ADVICE}", path.display());
        };
        let base = self.base.as_deref().unwrap_or_default();
        let note = format!(
            "{what} {} is touched by the change under review: it was read as of {base}",
            path.display()
        );
        let mut notes = self.notes.borrow_mut();
        let dir = self.dir.path().join(notes.len().to_string());
        std::fs::create_dir(&dir)?;
        let copy = dir.join(path.file_name().unwrap_or("file".as_ref()));
        std::fs::write(&copy, content)?;
        notes.push(note);
        Ok(copy)
    }

    /// The same for a file that may not have been given.
    pub fn given(&self, what: &str, path: Option<&Path>) -> Result<Option<PathBuf>> {
        path.map(|p| self.file(what, p)).transpose()
    }

    /// Refuses a log that the change shortened, rewrote or removed. What the
    /// gate itself has appended to a log in the repository is no change to
    /// what was there.
    pub fn check_log(&self, path: &Path) -> Result<()> {
        let Some((repo, rel)) = self.touched("--log", path)? else {
            return Ok(());
        };
        if self.base.is_none() {
            bail!(
                "--log {} is touched by the change under review, and without --diff its earlier version is not known: {ADVICE}",
                path.display()
            );
        }
        // One that was not there before holds nothing that could be missed.
        let Some(before) = self.before(&repo, &rel)? else {
            return Ok(());
        };
        let now = match std::fs::read(path) {
            Ok(now) => now,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to read {}", path.display()));
            }
        };
        if !now.starts_with(&before) {
            bail!(
                "--log {} does not hold what it held before the change under review: entries were removed or rewritten. {ADVICE}",
                path.display()
            );
        }
        Ok(())
    }
}

const ADVICE: &str = "keep the gate's keys, lists and log outside the repository";
