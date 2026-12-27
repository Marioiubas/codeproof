//! Writing the files a user asks for (`--output`, `--sign`, `--bless`, …).
//!
//! The output path is usually inside the repository under verification, which
//! may hold anything: a committed link `codeproof.sarif -> .git/config` made
//! a report overwrite the file it points to (1.0.0-rc.3 audit).

use crate::interrupt;
use anyhow::{Context, Result};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// Writes `content` to `path`, creating its directory. A regular file is
/// replaced as a whole, so a reader never sees half of it, and a link at
/// `path` is replaced, not followed. Pipes and devices (`/dev/stdout`) are
/// written to, unless a link in the repository leads there.
pub fn write_file(path: &Path, content: impl AsRef<[u8]>) -> Result<()> {
    write(path, content.as_ref()).with_context(|| format!("Failed to write {}", path.display()))
}

fn write(path: &Path, content: &[u8]) -> Result<()> {
    if is_stream(path) {
        // What a pipe has taken is not given to it again.
        return write_once(path, content);
    }
    with_patience(|| write_once(path, content))
}

/// Tries again, for a third of a second, what Windows refuses while another
/// process has the file: it says "Access is denied" of one that is being
/// removed, and that it is in use of one that is held (by another gate, or a
/// virus scanner that looks at each new file). Neither says whether that will
/// pass. Other systems have no such state.
pub(crate) fn with_patience<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let may_pass = |e: &anyhow::Error| {
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION
        let code = e.downcast_ref().and_then(std::io::Error::raw_os_error);
        cfg!(windows) && matches!(code, Some(5 | 32))
    };
    for _ in 0..30 {
        match attempt() {
            Err(e) if may_pass(&e) => std::thread::sleep(std::time::Duration::from_millis(10)),
            done => return done,
        }
    }
    attempt()
}

fn write_once(path: &Path, content: &[u8]) -> Result<()> {
    refuse_planted_links(path)?;
    std::fs::create_dir_all(parent(path))?;
    let is_link = is_link(path);
    // A link outside the repository is the user's own arrangement, and
    // `/dev/stdout` is one.
    if is_link && !is_in_checkout(path) {
        return if std::fs::metadata(path).is_ok_and(|m| !m.is_file()) {
            stream(path, open_stream(path)?, content)
        } else {
            Ok(std::fs::write(path, content)?)
        };
    }
    let existing = std::fs::symlink_metadata(path).ok().filter(|_| !is_link);
    if existing.as_ref().is_some_and(|m| !m.is_file()) {
        return stream(path, open_stream(path)?, content);
    }
    match write_beside(path, existing.as_ref(), content) {
        Ok(tmp) => {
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
        Err(Beside::NotMade(_)) if existing.is_some() => std::fs::write(path, content)?,
        Err(Beside::NotMade(e) | Beside::NotWritten(e)) => return Err(e.into()),
    }
    Ok(())
}

fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Opens a pipe or a device to be written, or a directory, which fails.
/// `None` for a pipe that nobody reads any more.
fn open_stream(path: &Path) -> std::io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.write(true);
    // On Linux, opening the pipe behind `/dev/stdout` anew waits for a
    // reader, as for a named pipe, but there is no name to find it by: none
    // comes when it has left.
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        let nameless =
            std::fs::metadata(path)?.file_type().is_fifo() && path.canonicalize().is_err();
        if nameless {
            options.custom_flags(libc::O_NONBLOCK);
            return match options.open(path) {
                Ok(file) => {
                    // SAFETY: changes the flags of a descriptor that is open.
                    // The open has just set the one; it had no other.
                    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, 0) } {
                        0 => Ok(Some(file)),
                        _ => Err(std::io::Error::last_os_error()),
                    }
                }
                Err(e) if e.raw_os_error() == Some(libc::ENXIO) => Ok(None),
                Err(e) => Err(e),
            };
        }
    }
    options.open(path).map(Some)
}

/// Writes to a pipe or a device. A reader that leaves early is no error, as
/// with standard output ([`crate::term::print`]).
fn stream(path: &Path, to: Option<File>, content: &[u8]) -> Result<()> {
    let written = match to {
        Some(mut to) => to.write_all(content).and_then(|()| to.flush()),
        None => Err(ErrorKind::BrokenPipe.into()),
    };
    match written {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => {
            eprintln!(
                "note: whoever read {} left before the end",
                crate::term::sanitize(&path.display().to_string())
            );
            Ok(())
        }
        other => Ok(other?),
    }
}

/// Why there is no file beside another one.
enum Beside {
    NotMade(std::io::Error),
    NotWritten(std::io::Error),
}

/// Writes `content` to a new file beside `path`, to be moved there. It is
/// like the `existing` one that it is to replace.
fn write_beside(
    path: &Path,
    existing: Option<&Metadata>,
    content: &[u8],
) -> std::result::Result<NamedTempFile, Beside> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".codeproof-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Of the file replaced; for a new one, what the umask leaves.
        let mode = existing.map_or(0o666, |m| m.permissions().mode() & 0o777);
        builder.permissions(std::fs::Permissions::from_mode(mode));
    }
    let mut tmp = builder.tempfile_in(parent(path)).map_err(Beside::NotMade)?;
    tmp.write_all(content).map_err(Beside::NotWritten)?;
    #[cfg(unix)]
    if let Some(m) = existing {
        use std::os::unix::fs::{MetadataExt, fchown};
        // The umask took bits away; the owner may be another user's, when
        // this runs as root in a container.
        tmp.as_file()
            .set_permissions(m.permissions())
            .map_err(Beside::NotWritten)?;
        let _ = fchown(tmp.as_file(), Some(m.uid()), Some(m.gid()));
    }
    #[cfg(not(unix))]
    let _ = existing;
    Ok(tmp)
}

/// A file that has all it needs to be written, and is not to be found yet.
///
/// For content that counts only once something else has happened: a decision
/// that has to be in the log first, which can then not be taken back because
/// the disk is full. Whatever was at the path is gone once this is prepared:
/// a file is empty until [`Prepared::put`], and stays so without it.
///
/// The general rule: the content belongs to the path as the user wrote it,
/// not to the file that was there. If directories are moved or links are
/// turned meanwhile, `put` writes where the path leads then, or fails. The
/// time between the two should be short all the same: gates prepare when the
/// log is theirs.
pub struct Prepared {
    path: PathBuf,
    content: Vec<u8>,
    place: Option<Place>,
}

enum Place {
    /// All of it, in a file to be moved to the path.
    Beside(NamedTempFile, interrupt::Registration),
    /// The file itself, which cannot be exchanged (a link of the user's, one
    /// that is mounted on its own, a directory that is not writable). It
    /// holds as many blanks, so that there is room.
    Itself(File),
    /// A pipe or a device takes what it is given at once.
    Stream(Option<File>),
}

/// Whether [`write_file`] would write to a pipe or a device (or fail, for a
/// directory): that can take as long as its reader does.
pub fn is_stream(path: &Path) -> bool {
    let there = if is_link(path) && !is_in_checkout(path) {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    there.is_ok_and(|m| !m.is_file() && !m.is_symlink())
}

/// Replaces the file at `path` by an empty one of the same mode and owner,
/// and says whether it held anything: nobody is to take that for what has yet
/// to be written there, and that is to be like it, whoever writes it. Where
/// no file is, none is made. One that cannot be exchanged (behind a link of
/// the user's, mounted on its own, in a directory that is not writable) is
/// emptied. A link in the repository is removed. Pipes, devices and
/// directories are left alone.
pub fn empty_older(path: &Path) -> Result<bool> {
    with_patience(|| empty(path)).with_context(|| format!("Failed to empty {}", path.display()))
}

fn empty(path: &Path) -> Result<bool> {
    refuse_planted_links(path)?;
    if is_stream(path) {
        return Ok(false);
    }
    let none_if_gone = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => Ok(false),
        _ => Err(e.into()),
    };
    let followed = is_link(path) && !is_in_checkout(path);
    let there = if followed {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    let there = match there {
        Err(e) => return none_if_gone(e),
        Ok(there) => there,
    };
    if there.is_symlink() {
        return std::fs::remove_file(path).map_or_else(none_if_gone, |()| Ok(true));
    }
    if there.len() == 0 {
        return Ok(false);
    }
    // Not in place: the file may have other names, which keep what they hold.
    if !followed && exchange(path, &there) {
        return Ok(true);
    }
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    if !followed {
        // Not through a link that has come there since.
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    }
    let file = match options.open(path) {
        Err(e) => return none_if_gone(e),
        Ok(file) => file,
    };
    // Not in the middle of what another gate writes there.
    let _turn = turn(&file);
    file.set_len(0)?;
    Ok(true)
}

/// Puts an empty file in the place of the one that is `there`, if it can be
/// exchanged.
fn exchange(path: &Path, there: &Metadata) -> bool {
    let Ok(tmp) = write_beside(path, Some(there), b"") else {
        return false;
    };
    let _undo = interrupt::register(interrupt::Cleanup::Temporary(tmp.path().into()));
    tmp.persist(path).is_ok()
}

/// Prepares to write `content` to `path`, as [`write_file`] would.
pub fn prepare(path: &Path, content: Vec<u8>) -> Result<Prepared> {
    let place = with_patience(|| place(path, &content))
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(Prepared {
        path: path.to_path_buf(),
        content,
        place: Some(place),
    })
}

fn place(path: &Path, content: &[u8]) -> Result<Place> {
    refuse_planted_links(path)?;
    std::fs::create_dir_all(parent(path))?;
    let is_link = is_link(path);
    let followed = is_link && !is_in_checkout(path);
    let there = if followed {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    let existing = there.ok().filter(|m| !m.is_symlink());
    if existing.as_ref().is_some_and(|m| !m.is_file()) {
        return Ok(Place::Stream(open_stream(path)?));
    }
    if is_link && !followed {
        std::fs::remove_file(path)?;
    }
    // Whether it can be exchanged is found by doing so. An empty file stays
    // there until the content is put, or for good.
    let beside = match &existing {
        Some(there) => !followed && exchange(path, there),
        None => !followed,
    };
    if beside {
        let tmp = match write_beside(path, existing.as_ref(), content) {
            Ok(tmp) => tmp,
            Err(Beside::NotMade(e) | Beside::NotWritten(e)) => return Err(e.into()),
        };
        let undo = interrupt::register(interrupt::Cleanup::Temporary(tmp.path().into()));
        tmp.as_file().sync_all()?;
        return Ok(Place::Beside(tmp, undo));
    }
    let open = |read| {
        let mut options = OpenOptions::new();
        options.read(read).write(true).create(true).truncate(false);
        options.open(path)
    };
    // One that may be written but not read will do.
    let mut file = open(true).or_else(|_| open(false))?;
    let turn = turn(&file);
    let blanks = vec![b' '; content.len()];
    let room = file
        .set_len(0)
        .and_then(|()| file.write_all(&blanks))
        .and_then(|()| file.sync_all());
    if let Err(e) = room {
        let _ = file.set_len(0);
        return Err(e.into());
    }
    drop(turn);
    Ok(Place::Itself(file))
}

struct Turn(File);

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Has other gates that write this very file wait, for a second at most: a
/// lock that somebody else holds means something else.
fn turn(file: &File) -> Option<Turn> {
    // On Windows a lock would keep the readers out.
    if !cfg!(unix) {
        return None;
    }
    let file = file.try_clone().ok()?;
    for _ in 0..100 {
        match file.try_lock() {
            Ok(()) => return Some(Turn(file)),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    None
}

impl Prepared {
    /// Puts the content at its path.
    pub fn put(mut self) -> Result<()> {
        let put = match self.place.take() {
            Some(Place::Beside(tmp, _undo)) => match tmp.persist(&self.path) {
                Ok(_) => Ok(()),
                // Its directory is gone, or something has come there that
                // cannot be exchanged.
                Err(_) => afresh(&self.path, &self.content),
            },
            Some(Place::Itself(mut file)) => {
                let _turn = turn(&file);
                let written = file
                    .rewind()
                    .and_then(|()| file.write_all(&self.content))
                    .and_then(|()| file.set_len(self.content.len() as u64));
                match written {
                    Ok(()) if leads_to(&self.path, &file, &self.content) => Ok(()),
                    // The path leads elsewhere now.
                    Ok(()) => afresh(&self.path, &self.content),
                    Err(e) => {
                        // Rather nothing than a part.
                        let _ = file.set_len(0);
                        Err(e.into())
                    }
                }
            }
            Some(Place::Stream(file)) => stream(&self.path, file, &self.content),
            None => Ok(()),
        };
        put.with_context(|| format!("Failed to write {}", self.path.display()))
    }
}

/// Writes `content` to a file at `path`, whatever was there before.
fn afresh(path: &Path, content: &[u8]) -> Result<()> {
    if is_stream(path) {
        anyhow::bail!("there is no longer a file there");
    }
    write(path, content)
}

/// Whether `path` leads to `file`, which holds `content`.
fn leads_to(path: &Path, file: &File, content: &[u8]) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = content;
        matches!(
            (std::fs::metadata(path), file.metadata()),
            (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino())
        )
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        std::fs::read(path).is_ok_and(|held| held == content)
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(Place::Itself(file)) = &mut self.place {
            let _turn = turn(file);
            // Not what another gate has written meanwhile.
            let mut held = Vec::new();
            if file.rewind().is_ok()
                && file.read_to_end(&mut held).is_ok()
                && held.iter().all(|b| *b == b' ')
            {
                let _ = file.set_len(0);
            }
        }
    }
}

/// Opens `path` to add to its end, creating it. In the repository, a link
/// at `path` is refused: what is there already cannot be replaced.
pub fn open_append(path: &Path) -> Result<File> {
    refuse_planted_append(path)?;
    let mut opts = OpenOptions::new();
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

/// Refuses to write `out` if that is the file `input`, given as `what`, by
/// whatever names, links and spellings the two are reached.
pub fn refuse_input(option: &str, out: &Path, what: &str, input: &Path) -> Result<()> {
    if std::fs::metadata(input).is_ok_and(|m| m.is_file()) && same_file(input, out) {
        anyhow::bail!(
            "{option} {} is the file given as {what}, which would be overwritten",
            out.display()
        );
    }
    Ok(())
}

/// Whether two paths lead to one file, or directory, that is there.
#[doc(hidden)]
pub fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!(
            (std::fs::metadata(a), std::fs::metadata(b)),
            (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino())
        )
    }
    #[cfg(not(unix))]
    {
        #[cfg(windows)]
        if let (Some(a), Some(b)) = (file_id(a), file_id(b)) {
            return a == b;
        }
        matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
    }
}

/// The volume of a file or directory and its number there, which its hard
/// links share.
#[cfg(windows)]
fn file_id(path: &Path) -> Option<(u32, u32, u32)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };
    // Without any access, so that one that another process holds opens too;
    // the flag is for directories.
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: the handle is open, and the structure is plain numbers.
    let info = unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return None;
        }
        info
    };
    Some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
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
    let Ok(dir) = parent(path).canonicalize() else {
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
