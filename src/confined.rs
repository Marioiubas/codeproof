//! File-system access to trees that untrusted code can write: the isolated
//! mode's workspace copy, the directories mounted into a container, and the
//! source tree while it is being copied.
//!
//! - [`read_confined`] reads a file back from such a tree without following
//!   a symbolic link anywhere below the tree's root, refuses anything but a
//!   regular file, and caps the size, so a planted `lcov.info ->
//!   /etc/shadow` or `-> /dev/zero` is an error, never host data in the
//!   report or an exhausted memory.
//! - [`copy_tree_unix`] copies a tree through directory file descriptors
//!   (`openat` with `O_NOFOLLOW`), so a directory swapped for a link while
//!   the copy runs cannot pull files from outside the tree into the copy.
//! - [`make_tree_removable`] gives the owner write access back on every
//!   directory of a tree, so that its removal does not stop at read-only
//!   directories.

use anyhow::{Context, Result};
use std::path::{Component, Path, PathBuf};

/// Largest coverage file read back from an isolated run (512 MiB).
pub const MAX_COVERAGE_BYTES: u64 = 512 * 1024 * 1024;

/// The relative path from `root` to `path`, refusing `..`, absolute and
/// prefix components: what is read must be named inside `root`.
fn relative_inside(root: &Path, path: &Path) -> Result<PathBuf> {
    // `path` names the file under `root` (`root/a/b`) or relative to it.
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel,
        Err(_) if path.is_relative() => path,
        Err(_) => anyhow::bail!(
            "{} is not inside {}: only files the run wrote there are read",
            path.display(),
            root.display()
        ),
    };
    let mut out = PathBuf::new();
    for c in rel.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => anyhow::bail!(
                "{} is not a plain path inside {}",
                path.display(),
                root.display()
            ),
        }
    }
    if out.as_os_str().is_empty() {
        anyhow::bail!("{} names the directory itself, not a file", path.display());
    }
    Ok(out)
}

/// Reads `path`, which must lie inside `root`, refusing a symbolic link at
/// any component below `root` (the final one included), anything that is
/// not a regular file (a FIFO, a device such as `/dev/zero`, a directory),
/// and a file larger than `max_bytes`. `root` itself is trusted and may be
/// reached through links (`/tmp` -> `/private/tmp`).
pub fn read_confined(root: &Path, path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let rel = relative_inside(root, path)?;
    let file = open_confined(root, &rel).with_context(|| {
        format!(
            "refusing to read {} back from {}",
            rel.display(),
            root.display()
        )
    })?;
    read_capped(file, max_bytes)
        .with_context(|| format!("reading {} back from {}", rel.display(), root.display()))
}

/// [`read_confined`], as UTF-8 text.
pub fn read_confined_to_string(root: &Path, path: &Path, max_bytes: u64) -> Result<String> {
    let bytes = read_confined(root, path, max_bytes)?;
    String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", path.display()))
}

/// Whether `path` (inside `root`) is a real directory reached without
/// following a link below `root`.
pub fn is_confined_dir(root: &Path, path: &Path) -> bool {
    let Ok(rel) = relative_inside(root, path) else {
        return false;
    };
    let mut cur = root.to_path_buf();
    for c in rel.components() {
        cur.push(c);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.is_dir() => {}
            _ => return false,
        }
    }
    true
}

fn read_capped(file: std::fs::File, max_bytes: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = file.metadata()?;
    if !meta.is_file() {
        anyhow::bail!("not a regular file");
    }
    if meta.len() > max_bytes {
        anyhow::bail!(
            "{} bytes, over the {max_bytes}-byte limit for files read back from a run",
            meta.len()
        );
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        anyhow::bail!("over the {max_bytes}-byte limit for files read back from a run");
    }
    Ok(buf)
}

#[cfg(unix)]
fn open_confined(root: &Path, rel: &Path) -> Result<std::fs::File> {
    let root_fd = open_path(root, libc::O_RDONLY | libc::O_DIRECTORY)
        .with_context(|| format!("opening {}", root.display()))?;
    let comps: Vec<&std::ffi::OsStr> = rel.iter().collect();
    let mut dir = root_fd;
    for (i, name) in comps.iter().enumerate() {
        let last = i + 1 == comps.len();
        let flags = if last {
            // Non-blocking, so a FIFO cannot hang the open; it is then
            // refused as not a regular file.
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK
        } else {
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_DIRECTORY
        };
        let fd = open_at(&dir, name, flags).map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP)
                || (!last && e.raw_os_error() == Some(libc::ENOTDIR))
            {
                anyhow::anyhow!("a symbolic link or non-directory in the path")
            } else {
                anyhow::Error::from(e)
            }
        })?;
        dir = fd;
    }
    // A non-blocking regular file reads normally.
    Ok(std::fs::File::from(dir))
}

#[cfg(not(unix))]
fn open_confined(root: &Path, rel: &Path) -> Result<std::fs::File> {
    // No `openat` here: check each component without following links. The
    // container is gone by the time outputs are read, so nothing races it.
    let mut cur = root.to_path_buf();
    let comps: Vec<_> = rel.iter().collect();
    for (i, c) in comps.iter().enumerate() {
        cur.push(c);
        let m = std::fs::symlink_metadata(&cur)?;
        if m.file_type().is_symlink() {
            anyhow::bail!("a symbolic link in the path");
        }
        let last = i + 1 == comps.len();
        if !last && !m.is_dir() {
            anyhow::bail!("a non-directory in the path");
        }
        if last && !m.is_file() {
            anyhow::bail!("not a regular file");
        }
    }
    Ok(std::fs::File::open(&cur)?)
}

#[cfg(unix)]
fn cstr(p: &std::ffi::OsStr) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))
}

#[cfg(unix)]
fn open_path(p: &Path, flags: libc::c_int) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    let c = cstr(p.as_os_str())?;
    // SAFETY: `c` is a valid NUL-terminated string; the returned descriptor
    // is checked and then owned.
    let fd = unsafe { libc::open(c.as_ptr(), flags | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a fresh, valid descriptor owned by nobody else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_at(
    dir: &std::os::fd::OwnedFd,
    name: &std::ffi::OsStr,
    flags: libc::c_int,
) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let c = cstr(name)?;
    // SAFETY: `dir` is an open directory descriptor and `c` a valid
    // NUL-terminated name; the result is checked and then owned.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), flags | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is a fresh, valid descriptor owned by nobody else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// `lstat` of `name` in directory `dir` (never follows a link).
#[cfg(unix)]
fn stat_at(dir: &std::os::fd::OwnedFd, name: &std::ffi::OsStr) -> std::io::Result<libc::stat> {
    use std::os::fd::AsRawFd;
    let c = cstr(name)?;
    // SAFETY: zeroed `stat` is a valid out-parameter; `dir` and `c` are valid.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            c.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(st)
}

#[cfg(unix)]
fn fstat(fd: &std::os::fd::OwnedFd) -> std::io::Result<libc::stat> {
    use std::os::fd::AsRawFd;
    // SAFETY: zeroed `stat` is a valid out-parameter; `fd` is open.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(st)
}

/// The names in directory `dir` (without `.` and `..`), read through the
/// descriptor rather than by path.
#[cfg(unix)]
fn list_dir(dir: &std::os::fd::OwnedFd) -> std::io::Result<Vec<std::ffi::OsString>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    // `fdopendir` takes ownership of the descriptor it is given: give it a
    // duplicate, so `dir` stays usable for `openat`.
    // SAFETY: plain descriptor duplication; checked below.
    let dup = unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `dup` is a valid directory descriptor; on success the DIR
    // stream owns it and `closedir` closes both.
    let stream = unsafe { libc::fdopendir(dup) };
    if stream.is_null() {
        let e = std::io::Error::last_os_error();
        // SAFETY: `fdopendir` failed, so `dup` is still ours to close.
        unsafe { libc::close(dup) };
        return Err(e);
    }
    // `fdopendir` starts at the descriptor's current offset; a duplicate
    // shares it with `dir`, which has never been read: offset 0.
    let mut names = Vec::new();
    loop {
        // SAFETY: `readdir` on a valid stream; errno is cleared first so the
        // end of the stream can be told from an error.
        unsafe { *errno_location() = 0 };
        let ent = unsafe { libc::readdir(stream) };
        if ent.is_null() {
            let err = unsafe { *errno_location() };
            // SAFETY: the stream is valid and closed exactly once.
            unsafe { libc::closedir(stream) };
            if err != 0 {
                return Err(std::io::Error::from_raw_os_error(err));
            }
            return Ok(names);
        }
        // SAFETY: `d_name` is a NUL-terminated array inside the entry,
        // valid until the next `readdir` on this stream.
        let name = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) };
        let bytes = name.to_bytes();
        if bytes != b"." && bytes != b".." {
            names.push(std::ffi::OsStr::from_bytes(bytes).to_owned());
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
unsafe fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__errno_location() }
}

#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
unsafe fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__error() }
}

#[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
unsafe fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__errno() }
}

/// [`crate::exec::copy_tree_for_isolation`] on Unix: walks `src` through
/// directory descriptors, opening every directory and file with
/// `O_NOFOLLOW` relative to its parent's descriptor. A directory or file
/// swapped for a link while the copy runs is never followed: the open
/// fails and so does the copy. `dst` (which must not exist) is created.
#[cfg(unix)]
pub fn copy_tree_unix(src: &Path, dst: &Path) -> Result<()> {
    copy_tree_unix_observed(src, dst, &mut |_| {})
}

/// [`copy_tree_unix`], calling `opened` with each source directory's path
/// right after its descriptor is opened, before anything is read from it
/// (for tests that change the tree at that moment).
#[cfg(unix)]
#[doc(hidden)]
pub fn copy_tree_unix_observed(
    src: &Path,
    dst: &Path,
    opened: &mut dyn FnMut(&Path),
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root_fd = open_path(src, libc::O_RDONLY | libc::O_DIRECTORY)
        .with_context(|| format!("opening {}", src.display()))?;
    let root_st = fstat(&root_fd)?;
    std::fs::create_dir(dst).with_context(|| format!("creating {}", dst.display()))?;
    // The copy may be made inside the tree (`copy_tree_for_isolation` is
    // public): never copy it into itself.
    let dst_st = std::fs::symlink_metadata(dst)?;
    let dst_id = {
        use std::os::unix::fs::MetadataExt;
        (dst_st.dev(), dst_st.ino())
    };
    // Directory permissions are applied once their contents are copied, so
    // a read-only source directory does not block the copy into it.
    let mut dir_perms = vec![(dst.to_path_buf(), mode_bits(root_st.st_mode) & 0o7777)];
    opened(src);
    let mut stack = vec![(root_fd, src.to_path_buf(), dst.to_path_buf(), true)];
    while let Some((dir_fd, from_dir, to_dir, top)) = stack.pop() {
        let names = list_dir(&dir_fd).with_context(|| format!("reading {}", from_dir.display()))?;
        for name in names {
            if top && name == ".git" {
                continue;
            }
            let from = from_dir.join(&name);
            let to = to_dir.join(&name);
            let st =
                stat_at(&dir_fd, &name).with_context(|| format!("reading {}", from.display()))?;
            match mode_bits(st.st_mode) & mode_bits(libc::S_IFMT) {
                m if m == mode_bits(libc::S_IFLNK) => copy_link_at(&dir_fd, &name, &from, &to)?,
                m if m == mode_bits(libc::S_IFDIR) => {
                    let fd = open_at(
                        &dir_fd,
                        &name,
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
                    )
                    .with_context(|| {
                        format!("opening {} (changed while copying?)", from.display())
                    })?;
                    opened(&from);
                    let fst = fstat(&fd)?;
                    if (fst.st_dev as u64, fst.st_ino as u64) == dst_id {
                        continue;
                    }
                    std::fs::create_dir(&to)
                        .with_context(|| format!("creating {}", to.display()))?;
                    dir_perms.push((to.clone(), mode_bits(fst.st_mode) & 0o7777));
                    stack.push((fd, from, to, false));
                }
                m if m == mode_bits(libc::S_IFREG) => copy_file_at(&dir_fd, &name, &from, &to)?,
                // Sockets, FIFOs and devices are not copied.
                _ => {}
            }
        }
    }
    // Deepest first, so a read-only parent is restricted after its children.
    for (dir, mode) in dir_perms.into_iter().rev() {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("setting permissions on {}", dir.display()))?;
    }
    Ok(())
}

/// `mode_t` is `u32` on Linux and `u16` on macOS.
#[cfg(unix)]
#[allow(clippy::useless_conversion)]
fn mode_bits(m: libc::mode_t) -> u32 {
    u32::from(m)
}

#[cfg(unix)]
fn copy_file_at(
    dir: &std::os::fd::OwnedFd,
    name: &std::ffi::OsStr,
    from: &Path,
    to: &Path,
) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let fd = open_at(
        dir,
        name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
    )
    .with_context(|| format!("opening {} (changed while copying?)", from.display()))?;
    let mut src = std::fs::File::from(fd);
    let meta = src.metadata()?;
    if !meta.is_file() {
        anyhow::bail!(
            "{} changed while copying (no longer a regular file)",
            from.display()
        );
    }
    let mode = meta.permissions().mode() & 0o777;
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(to)
        .with_context(|| format!("creating {}", to.display()))?;
    // `io::copy` between two files uses `copy_file_range` on Linux, which
    // may share extents (reflink) where the filesystem allows.
    std::io::copy(&mut src, &mut out).with_context(|| format!("copying {}", from.display()))?;
    out.set_permissions(std::fs::Permissions::from_mode(mode))?;
    let mut times = std::fs::FileTimes::new();
    if let Ok(m) = meta.modified() {
        times = times.set_modified(m);
    }
    if let Ok(a) = meta.accessed() {
        times = times.set_accessed(a);
    }
    let _ = out.set_times(times);
    Ok(())
}

#[cfg(unix)]
fn copy_link_at(
    dir: &std::os::fd::OwnedFd,
    name: &std::ffi::OsStr,
    from: &Path,
    to: &Path,
) -> Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let c = cstr(name)?;
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: `buf` is valid for its full length; `dir` and `c` are valid.
        let n = unsafe {
            libc::readlinkat(
                dir.as_raw_fd(),
                c.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if n < 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("reading link {}", from.display()));
        }
        let n = n as usize;
        if n < buf.len() {
            buf.truncate(n);
            break;
        }
        buf.resize(buf.len() * 2, 0);
    }
    let target = std::ffi::OsStr::from_bytes(&buf);
    std::os::unix::fs::symlink(target, to)
        .with_context(|| format!("recreating link {}", from.display()))?;
    Ok(())
}

/// Gives the owner write access back on every directory under `root` (links
/// are never followed) and, on Windows, clears the read-only attribute of
/// every file, so that `root` can be removed.
pub fn make_tree_removable(root: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let mode = meta.permissions().mode();
            if mode & 0o700 != 0o700 {
                let _ =
                    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode | 0o700));
            }
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        stack.push(e.path());
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let Ok(t) = e.file_type() else { continue };
                if t.is_symlink() {
                    continue;
                }
                if let Ok(meta) = e.metadata() {
                    let mut perm = meta.permissions();
                    if perm.readonly() {
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = std::fs::set_permissions(e.path(), perm);
                    }
                }
                if t.is_dir() {
                    stack.push(e.path());
                }
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = root;
}

/// Removes the tree at `root` after [`make_tree_removable`]. Errors are
/// ignored: this is cleanup.
pub fn remove_tree(root: &Path) {
    make_tree_removable(root);
    let _ = std::fs::remove_dir_all(root);
}
