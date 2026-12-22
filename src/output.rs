//! Writing the files a user asks for (`--output`, `--sign`, `--bless`, …).
//!
//! The output path is usually inside the repository under verification, which
//! may hold anything: a committed link `codeproof.sarif -> .git/config` made
//! a report overwrite the file it points to (1.0.0-rc.3 audit).

use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes `content` to `path`, creating its directory. A regular file is
/// replaced as a whole, so a reader never sees half of it, and a link at
/// `path` is replaced, not followed. Pipes and devices (`/dev/stdout`) are
/// written to.
pub fn write_file(path: &Path, content: impl AsRef<[u8]>) -> Result<()> {
    write(path, content.as_ref()).with_context(|| format!("Failed to write {}", path.display()))
}

fn write(path: &Path, content: &[u8]) -> Result<()> {
    refuse_planted_links(path)?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;
    // Follows links: `/dev/stdout` is one.
    let existing = std::fs::metadata(path).ok();
    if existing.as_ref().is_some_and(|m| !m.is_file()) {
        std::fs::write(path, content)?;
        return Ok(());
    }
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    // A link outside the repository is the user's own arrangement.
    if is_link && !is_in_checkout(path) {
        std::fs::write(path, content)?;
        return Ok(());
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix(".codeproof-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Of the file replaced; for a new one, what the umask leaves.
        let mode = existing
            .filter(|_| !is_link)
            .map_or(0o666, |m| m.permissions().mode() & 0o777);
        builder.permissions(std::fs::Permissions::from_mode(mode));
    }
    match builder.tempfile_in(parent) {
        Ok(mut tmp) => {
            tmp.write_all(content)?;
            tmp.persist(path).map_err(|e| e.error)?;
        }
        // The file may be writable although its directory is not.
        Err(_) if !is_link && path.is_file() => std::fs::write(path, content)?,
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Refuses a path that a link inside the repository, or inside the current
/// directory, redirects: writing there would reach a place the repository
/// chose. A link at `path` itself is not checked.
pub fn refuse_planted_links(path: &Path) -> Result<()> {
    let absolute = std::path::absolute(path)?;
    let mut walked = PathBuf::new();
    for part in absolute.parent().into_iter().flat_map(Path::components) {
        walked.push(part);
        let is_link = std::fs::symlink_metadata(&walked).is_ok_and(|m| m.file_type().is_symlink());
        if is_link && is_in_checkout(&walked) {
            anyhow::bail!(
                "{} is a symbolic link inside the repository and is not followed; pass the real directory",
                walked.display()
            );
        }
    }
    Ok(())
}

/// Whether the entry `path` lies in a git work tree or below the current
/// directory.
fn is_in_checkout(path: &Path) -> bool {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let Ok(dir) = parent.canonicalize() else {
        return false;
    };
    let below_current = std::env::current_dir()
        .and_then(|c| c.canonicalize())
        .is_ok_and(|c| c.parent().is_some() && dir.starts_with(&c));
    below_current
        || dir
            .ancestors()
            .any(|a| std::fs::symlink_metadata(a.join(".git")).is_ok())
}
