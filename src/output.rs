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
/// written to, unless a link in the repository leads there.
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
    let is_link = is_link(path);
    // A link outside the repository is the user's own arrangement, and
    // `/dev/stdout` is one.
    if is_link && !is_in_checkout(path) {
        std::fs::write(path, content)?;
        return Ok(());
    }
    let existing = std::fs::symlink_metadata(path).ok().filter(|_| !is_link);
    if existing.as_ref().is_some_and(|m| !m.is_file()) {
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
            .as_ref()
            .map_or(0o666, |m| m.permissions().mode() & 0o777);
        builder.permissions(std::fs::Permissions::from_mode(mode));
    }
    match builder.tempfile_in(parent) {
        Ok(mut tmp) => {
            tmp.write_all(content)?;
            #[cfg(unix)]
            if let Some(m) = &existing {
                use std::os::unix::fs::{MetadataExt, fchown};
                // The umask took bits away; the owner may be another user's,
                // when this runs as root in a container.
                tmp.as_file().set_permissions(m.permissions())?;
                let _ = fchown(tmp.as_file(), Some(m.uid()), Some(m.gid()));
            }
            // A file mounted on its own (`docker run -v r.json:/r.json`)
            // cannot be replaced, only written.
            if let Err(e) = tmp.persist(path) {
                if existing.is_none() {
                    return Err(e.error.into());
                }
                std::fs::write(path, content)?;
            }
        }
        // The file may be writable although its directory is not.
        Err(_) if existing.is_some() => std::fs::write(path, content)?,
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Opens `path` to add to its end, creating it. In the repository, a link
/// at `path` is refused: what is there already cannot be replaced.
pub fn open_append(path: &Path) -> Result<std::fs::File> {
    refuse_planted_append(path)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    if is_in_checkout(path) {
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut opts, libc::O_NOFOLLOW);
    }
    opts.open(path)
        .with_context(|| format!("Failed to open {}", path.display()))
}

/// Refuses to append where a link in the repository leads, as
/// [`open_append`] does.
pub(crate) fn refuse_planted_append(path: &Path) -> Result<()> {
    refuse_planted_links(path)?;
    if is_in_checkout(path) && is_link(path) {
        anyhow::bail!(
            "{} is a symbolic link inside the repository and is not followed; pass the real file",
            path.display()
        );
    }
    Ok(())
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Refuses a path that a link inside the repository, or inside the current
/// directory, redirects: writing there would reach a place the repository
/// chose. A link at `path` itself is not checked.
pub fn refuse_planted_links(path: &Path) -> Result<()> {
    let absolute = std::path::absolute(path)?;
    let mut walked = PathBuf::new();
    for part in absolute.parent().into_iter().flat_map(Path::components) {
        walked.push(part);
        if is_link(&walked) && is_in_checkout(&walked) {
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
pub(crate) fn is_in_checkout(path: &Path) -> bool {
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
    below_current || in_work_tree(&dir)
}

/// Whether the directory `dir` lies in a git work tree.
pub(crate) fn in_work_tree(dir: &Path) -> bool {
    dir.ancestors()
        .any(|a| std::fs::symlink_metadata(a.join(".git")).is_ok())
}
