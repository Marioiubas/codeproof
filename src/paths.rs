//! Platform-independent path handling: the one place where a filesystem
//! path becomes a repository-relative string, and where Windows path forms
//! (drive letters, UNC and `\\?\` verbatim paths, reserved device names)
//! are recognised.
//!
//! Every repository-relative path CodeProof writes into a report, proof,
//! hash or cache key uses `/` separators on every platform, so the same tree
//! produces byte-identical output on Linux, macOS and Windows.
//!
//! The parsing functions here work on plain strings and do not depend on
//! the platform they run on: Windows forms are recognised (and tested) on
//! Linux too. Only the functions that touch the filesystem
//! ([`canonicalize`], [`to_repo_relative`], [`is_inside`],
//! [`is_reserved_on_this_platform`]) behave per platform.
//!
//! **Case.** Repository-relative paths are case-sensitive on every
//! platform, as git's are: `src/A.rs` and `src/a.rs` are different paths.
//! On a case-insensitive filesystem (the Windows and macOS defaults) git
//! cannot check both out; whichever one is on disk is scanned once, under
//! its on-disk name. When a list of paths from elsewhere (a diff, a coverage
//! report) holds two that differ only by case, [`case_collisions`] finds
//! them and [`dedup_case_insensitive`] keeps the first in byte order, so
//! the result is the same whatever order the input came in.
//! "Is this inside the root" checks ([`is_inside`]) compare case-insensitively
//! on Windows only, after both sides were canonicalized by the OS.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// True where the default filesystem ignores case for path lookups and
/// prefix checks must too.
pub const CASE_INSENSITIVE_PATHS: bool = cfg!(windows);

/// `s` with every `\` replaced by `/`.
pub fn normalize_separators(s: &str) -> String {
    s.replace('\\', "/")
}

/// A path as a `/`-separated string (lossy for non-UTF-8 names).
pub fn to_slash(p: &Path) -> String {
    normalize_separators(&p.to_string_lossy())
}

/// Removes a Win32 verbatim prefix when the path means the same without it:
/// `\\?\C:\x` becomes `C:\x` and `\\?\UNC\server\share\x` becomes
/// `\\server\share\x`. Anything else (device paths such as `\\.\pipe\x`,
/// volume GUIDs, `\\?\GLOBALROOT`, or a path that would change meaning,
/// such as one with a reserved device name, a trailing dot or space, a
/// `.`/`..` component or more than 260 characters) is returned unchanged.
/// Both separators are accepted, so the function is usable on any platform.
pub fn strip_verbatim(s: &str) -> Cow<'_, str> {
    let is_sep = |c: char| c == '\\' || c == '/';
    let Some(rest) = s
        .strip_prefix("\\\\?\\")
        .or_else(|| s.strip_prefix("//?/"))
        .or_else(|| s.strip_prefix("\\??\\"))
    else {
        return Cow::Borrowed(s);
    };
    let (stripped, tail) = if rest.len() >= 4
        && rest[..3].eq_ignore_ascii_case("UNC")
        && rest[3..].starts_with(is_sep)
    {
        let tail = &rest[4..];
        // `\\?\UNC\server\share` needs both a server and a share.
        let mut parts = tail.splitn(3, is_sep);
        let (server, share) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if server.is_empty() || share.is_empty() {
            return Cow::Borrowed(s);
        }
        (format!(r"\\{tail}"), tail)
    } else {
        let b = rest.as_bytes();
        let disk = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
        if !disk || (b.len() > 2 && !is_sep(b[2] as char)) {
            return Cow::Borrowed(s);
        }
        let out = if b.len() == 2 {
            format!("{rest}\\")
        } else {
            rest.to_string()
        };
        (out, &rest[2.min(rest.len())..])
    };
    // MAX_PATH (260) counts the terminating NUL.
    if stripped.len() >= 260 {
        return Cow::Borrowed(s);
    }
    for comp in tail.split(is_sep).filter(|c| !c.is_empty()) {
        if comp == "."
            || comp == ".."
            || comp.ends_with(['.', ' '])
            || is_reserved_windows_name(comp)
            || comp.contains(['<', '>', ':', '"', '|', '?', '*'])
        {
            return Cow::Borrowed(s);
        }
    }
    Cow::Owned(stripped)
}

/// Whether `name` (one path component) is a name Windows reserves for a
/// device: CON, PRN, AUX, NUL, COM0–9, LPT0–9 (and the superscript-digit
/// forms), CONIN$ and CONOUT$, in any case, with or without an extension
/// and with trailing spaces or dots. Opening such a file by its plain
/// (non-verbatim) path on Windows opens the device instead.
pub fn is_reserved_windows_name(name: &str) -> bool {
    // Win32 ignores trailing dots and spaces, and the extension.
    let base = name.split('.').next().unwrap_or("");
    let base = base.trim_end_matches([' ', '.']);
    let upper = base.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let Some(prefix) = upper.get(..3) else {
                return false;
            };
            if prefix != "COM" && prefix != "LPT" {
                return false;
            }
            let digit = &base[3..];
            let mut chars = digit.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        }
    }
}

/// Whether any component of `rel` (either separator) is a reserved
/// Windows device name.
pub fn has_reserved_windows_component(rel: &str) -> bool {
    rel.split(['/', '\\']).any(is_reserved_windows_name)
}

/// Whether `s` is absolute or rooted in any platform's sense, or carries a
/// drive or UNC prefix: `/x`, `\x`, `C:\x`, `C:/x`, the drive-relative `C:x`,
/// `\\server\share`, `\\?\…` and `\\.\…`. A path that passes this check
/// cannot reach outside a directory it is joined to by a prefix or root on
/// any platform.
pub fn is_rooted_or_prefixed(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with(['/', '\\']) || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// Whether `rel` is a plain relative path that stays inside whatever it is
/// joined to on every platform: not empty, not rooted or prefixed (see
/// [`is_rooted_or_prefixed`]), and no `..` component, with `/` and `\` both
/// treated as separators (so a path written on one OS is judged the same
/// on another).
pub fn is_portable_relative(rel: &str) -> bool {
    !rel.trim().is_empty()
        && !is_rooted_or_prefixed(rel)
        && !rel.contains('\0')
        && rel.split(['/', '\\']).all(|c| c != "..")
}

/// Splits a `/`- or `\`-separated path into its prefix (drive, UNC share or
/// root; drive letter upper-cased, server and share lower-cased) and its
/// components, dropping empty and `.` components. Pure string logic, the
/// same on every platform.
/// For comparing two paths only: drops a verbatim prefix whatever follows
/// it (`\\?\C:\x` → `C:\x`, `\\?\UNC\s\h` → `\\s\h`). Canonical OS paths
/// carry the prefix whenever they are long or unusual, so whether the plain
/// form would mean the same file (what [`strip_verbatim`] checks) does not
/// matter when both sides are canonical; `..` is refused separately.
fn verbatim_for_compare(s: &str) -> String {
    let n = s.replace('\\', "/");
    let rest = n.strip_prefix("//?/").or_else(|| n.strip_prefix("/??/"));
    match rest {
        Some(r)
            if r.len() >= 4 && r[..3].eq_ignore_ascii_case("UNC") && r.as_bytes()[3] == b'/' =>
        {
            format!("//{}", &r[4..])
        }
        Some(r)
            if r.len() >= 2 && r.as_bytes()[0].is_ascii_alphabetic() && r.as_bytes()[1] == b':' =>
        {
            r.to_string()
        }
        _ => n,
    }
}

fn split_windows(s: &str) -> (String, Vec<String>) {
    let norm = verbatim_for_compare(s);
    let (prefix, rest) = if let Some(unc) = norm.strip_prefix("//") {
        let mut it = unc.splitn(3, '/');
        let server = it.next().unwrap_or("");
        let share = it.next().unwrap_or("");
        let rest = it.next().unwrap_or("");
        (
            format!(
                "//{}/{}",
                server.to_ascii_lowercase(),
                share.to_ascii_lowercase()
            ),
            rest,
        )
    } else if norm.len() >= 2 && norm.as_bytes()[0].is_ascii_alphabetic() && &norm[1..2] == ":" {
        let rooted = norm[2..].starts_with('/');
        (
            format!(
                "{}:{}",
                norm[..1].to_ascii_uppercase(),
                if rooted { "/" } else { "" }
            ),
            &norm[2..],
        )
    } else if norm.starts_with('/') {
        ("/".to_string(), norm.as_str())
    } else {
        (String::new(), norm.as_str())
    };
    let comps = rest
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .map(str::to_string)
        .collect();
    (prefix, comps)
}

/// The part of `path` below `root`, `/`-separated, or `None` when `path`
/// is not inside `root`. Both are parsed as Windows-style or POSIX paths
/// (either separator, drive letters, UNC and verbatim prefixes), `.`
/// components and repeated separators are ignored, and a `..` component in
/// either makes the answer `None` (paths must be canonical). With
/// `case_insensitive`, components compare without regard to case; drive
/// letters and UNC server/share names always do. A drive-relative `C:x` is
/// never inside a rooted `C:\…`. `path == root` gives `Some("")`.
pub fn strip_root_prefix(root: &str, path: &str, case_insensitive: bool) -> Option<String> {
    let (rp, rc) = split_windows(root);
    let (pp, pc) = split_windows(path);
    let dotdot = |c: &[String]| c.iter().any(|x| x == "..");
    if rp != pp || dotdot(&rc) || dotdot(&pc) || pc.len() < rc.len() {
        return None;
    }
    let same = |a: &String, b: &String| {
        // ASCII folding only: Unicode lower-casing would equate, e.g., the
        // Kelvin sign with `k`, which NTFS keeps apart. A non-ASCII case
        // difference therefore reads as "outside" (fail closed).
        if case_insensitive {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    if !rc.iter().zip(&pc).all(|(a, b)| same(a, b)) {
        return None;
    }
    Some(pc[rc.len()..].join("/"))
}

/// The key two paths share when they differ only by case.
pub fn case_fold_key(rel: &str) -> String {
    normalize_separators(rel).to_lowercase()
}

/// Groups of paths in `paths` that differ only by case (each group sorted,
/// groups in order of their first member). Empty when there are none.
pub fn case_collisions<S: AsRef<str>>(paths: &[S]) -> Vec<Vec<String>> {
    let mut groups: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for p in paths {
        groups
            .entry(case_fold_key(p.as_ref()))
            .or_default()
            .insert(p.as_ref().to_string());
    }
    let mut out: Vec<Vec<String>> = groups
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|g| g.into_iter().collect())
        .collect();
    out.sort();
    out
}

/// `paths` sorted by byte order with every later path that differs from an
/// earlier one only by case removed: deterministic whatever the input order.
pub fn dedup_case_insensitive(paths: &[String]) -> Vec<String> {
    let mut sorted = paths.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut seen = std::collections::BTreeSet::new();
    sorted
        .into_iter()
        .filter(|p| seen.insert(case_fold_key(p)))
        .collect()
}

/// Whether the platform's default filesystem is case-insensitive (NTFS on
/// Windows, APFS on macOS). A volume can differ; code that relies on this
/// only uses it to drop names that are provably the same file.
pub const CASE_INSENSITIVE_DEFAULT_FS: bool = cfg!(any(windows, target_os = "macos"));

/// `paths` with case collisions resolved for a case-insensitive filesystem:
/// of names that differ only by case, those in `on_disk` (the spellings a
/// directory walk found) are kept; when none is, the first in byte order
/// is. Names without a collision are kept as they are.
pub fn resolve_case_collisions(
    paths: &std::collections::BTreeSet<String>,
    on_disk: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeSet<String> {
    let mut groups: std::collections::BTreeMap<String, Vec<&String>> = Default::default();
    for p in paths {
        groups.entry(case_fold_key(p)).or_default().push(p);
    }
    let mut out = std::collections::BTreeSet::new();
    for members in groups.into_values() {
        if members.len() == 1 {
            out.insert(members[0].clone());
            continue;
        }
        let found: Vec<&&String> = members.iter().filter(|m| on_disk.contains(**m)).collect();
        if found.is_empty() {
            // `members` is in byte order (it came from a `BTreeSet`).
            out.insert(members[0].clone());
        } else {
            out.extend(found.into_iter().map(|m| (*m).clone()));
        }
    }
    out
}

/// `fs::canonicalize` without the `\\?\` verbatim prefix Windows adds (when
/// the path means the same without it), so canonical paths can be compared
/// with, joined to and shown alongside ordinary ones. Identical to
/// `fs::canonicalize` elsewhere.
pub fn canonicalize<P: AsRef<Path>>(p: P) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    Ok(strip_verbatim_path(c))
}

/// [`canonicalize`] as a method: `path.canonical()` in place of
/// `path.canonicalize()`.
pub trait PathExt {
    /// See [`canonicalize`].
    fn canonical(&self) -> std::io::Result<PathBuf>;
}

impl PathExt for Path {
    fn canonical(&self) -> std::io::Result<PathBuf> {
        canonicalize(self)
    }
}

/// [`strip_verbatim`] for a `PathBuf`; a no-op off Windows, where `\\?\`
/// is an ordinary (if odd) file name.
pub fn strip_verbatim_path(p: PathBuf) -> PathBuf {
    if cfg!(windows)
        && let Some(s) = p.to_str()
        && let Cow::Owned(o) = strip_verbatim(s)
    {
        return PathBuf::from(o);
    }
    p
}

/// `path` relative to `root`, `/`-separated, when it lies inside it
/// (compared component-wise; case-insensitively on Windows). `path` and
/// `root` should be in the same form (both canonical, or `path` produced by
/// walking `root`).
pub fn to_repo_relative(root: &Path, path: &Path) -> Option<String> {
    if let Ok(rel) = path.strip_prefix(root) {
        return Some(to_slash(rel));
    }
    if cfg!(windows) {
        return strip_root_prefix(
            &root.to_string_lossy(),
            &path.to_string_lossy(),
            CASE_INSENSITIVE_PATHS,
        );
    }
    None
}

/// Whether `path` lies inside (or is) `root`. Both should be canonical
/// (see [`canonicalize`]); on Windows the comparison also ignores case and
/// verbatim prefixes, so `\\?\C:\Repo\x` is inside `c:\repo`, while a
/// drive-relative `C:x` or a different drive or UNC share never is.
pub fn is_inside(root: &Path, path: &Path) -> bool {
    use std::path::Component;
    let dotdot = |p: &Path| p.components().any(|c| c == Component::ParentDir);
    if dotdot(root) || dotdot(path) {
        return false;
    }
    if path.starts_with(root) {
        return true;
    }
    cfg!(windows)
        && strip_root_prefix(
            &root.to_string_lossy(),
            &path.to_string_lossy(),
            CASE_INSENSITIVE_PATHS,
        )
        .is_some()
}

/// Whether opening `path` by name would reach a device rather than a file
/// on this platform: true on Windows when its file name is a reserved
/// device name (see [`is_reserved_windows_name`]) and the path is not in
/// verbatim form; always false elsewhere. Such a file (git can hold
/// `con.py` or `aux.rs`) is treated as unreadable and skipped, like any
/// file that cannot be read.
pub fn is_reserved_on_this_platform(path: &Path) -> bool {
    cfg!(windows)
        && !path.to_string_lossy().starts_with("\\\\?\\")
        && path
            .file_name()
            .is_some_and(|n| is_reserved_windows_name(&n.to_string_lossy()))
}

/// `fs::read_to_string`, refusing (as `InvalidInput`) a path that would
/// open a device on this platform (see [`is_reserved_on_this_platform`]).
pub fn read_to_string(path: &Path) -> std::io::Result<String> {
    refuse_device(path)?;
    std::fs::read_to_string(path)
}

/// `fs::read`, refusing a path that would open a device on this platform.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    refuse_device(path)?;
    std::fs::read(path)
}

fn refuse_device(path: &Path) -> std::io::Result<()> {
    if is_reserved_on_this_platform(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "{} is a reserved Windows device name and is not read",
                path.display()
            ),
        ));
    }
    Ok(())
}

/// The first directory on the way from `root` down to `path` that is a link,
/// if one is. The root itself may be reached through one, and `path` may be
/// one: neither leads what is written there out of the project.
pub(crate) fn linked_directory(root: &Path, path: &Path) -> Option<PathBuf> {
    let below = path.strip_prefix(root).ok()?;
    let mut at = root.to_path_buf();
    for part in below.parent()?.components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return Some(at);
        }
    }
    None
}

/// A file, or a link, taken out of the way: see [`SavedFile::take`].
///
/// Both of its places are below the project, and are only used while no
/// directory on the way to them is a link: a repository could commit the file
/// put aside and a link where it belongs, and so have it written anywhere
/// (1.0.0-rc.8 audit). That is asked before each move, as the command that
/// runs in between can make a link as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFile {
    root: PathBuf,
    path: PathBuf,
    /// Where it is meanwhile. It stays on disk, so that a run that is killed
    /// loses nothing.
    aside: PathBuf,
}

impl SavedFile {
    /// Below the root. Not next to the file: a tool that reads a whole
    /// directory would still find it there.
    const DIR: [&str; 2] = [".codeproof", "aside"];

    fn new(root: &Path, path: &Path) -> Option<Self> {
        let below = path.strip_prefix(root).ok()?;
        let plain = |c| matches!(c, std::path::Component::Normal(_));
        if !below.components().all(plain) || below.as_os_str().is_empty() {
            return None;
        }
        Some(Self {
            root: root.to_path_buf(),
            path: path.to_path_buf(),
            aside: root.join(Self::DIR[0]).join(Self::DIR[1]).join(below),
        })
    }

    /// The link that leads to one of its places, if there is one.
    fn led_away(&self) -> Option<PathBuf> {
        linked_directory(&self.root, &self.path)
            .or_else(|| linked_directory(&self.root, &self.aside))
    }

    /// Moves the file or link at `path`, below `root`; `None` when there is
    /// none.
    pub fn take(root: &Path, path: &Path) -> std::io::Result<Option<Self>> {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            return Ok(None);
        };
        if meta.is_dir() {
            return Ok(None);
        }
        let saved = Self::new(root, path)
            .ok_or_else(|| std::io::Error::other("it is not below the project"))?;
        if let Some(link) = saved.led_away() {
            return Err(std::io::Error::other(format!(
                "{} is a symbolic link inside the project and is not followed; use the real directory",
                link.display()
            )));
        }
        if let Some(dir) = saved.aside.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if std::fs::rename(path, &saved.aside).is_err() {
            // In a directory mounted on its own.
            std::fs::copy(path, &saved.aside)?;
            std::fs::remove_file(path)?;
        }
        Ok(Some(saved))
    }

    /// The files at `place` below `root`, or in it, that a run which was
    /// killed left aside. What git tracks there was committed, and is no such
    /// file.
    pub fn left(root: &Path, place: &Path) -> Vec<Self> {
        let Some(at) = Self::new(root, &root.join(place)) else {
            return Vec::new();
        };
        let mut found = match std::fs::symlink_metadata(&at.aside) {
            _ if at.led_away().is_some() => Vec::new(),
            Ok(m) if m.is_dir() => std::fs::read_dir(&at.aside)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
                .map(|e| Self {
                    root: root.to_path_buf(),
                    path: at.path.join(e.file_name()),
                    aside: e.path(),
                })
                .filter(|s| s.led_away().is_none())
                .collect(),
            Ok(_) => vec![at],
            Err(_) => Vec::new(),
        };
        if !found.is_empty()
            && let crate::git::Tracked::Files(tracked) = crate::git::tracked_files(root)
        {
            let dir: PathBuf = Self::DIR.iter().collect();
            let committed: std::collections::HashSet<&Path> = tracked
                .iter()
                .map(PathBuf::as_path)
                .filter(|p| p.starts_with(&dir))
                .collect();
            let aside = |s: &Self| s.aside.strip_prefix(root).map(Path::to_path_buf);
            found.retain(|s| !aside(s).is_ok_and(|p| committed.contains(p.as_path())));
        }
        found
    }

    /// Puts it back as it was, unless something else is there now. If a link
    /// leads to its place by now, it stays where it is.
    pub fn restore(&self) {
        if self.led_away().is_some() {
            return;
        }
        if std::fs::symlink_metadata(&self.path).is_ok() {
            let _ = std::fs::remove_file(&self.aside);
        } else {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::rename(&self.aside, &self.path).is_err()
                && std::fs::copy(&self.aside, &self.path).is_ok()
            {
                let _ = std::fs::remove_file(&self.aside);
            }
        }
        // The directories made for it, where nothing else is in them.
        let ours = self.aside.ancestors().skip(1);
        for dir in ours.take_while(|d| d.components().any(|c| c.as_os_str() == Self::DIR[0])) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // @req(CP-66)
    #[test]
    fn separators_are_normalized_to_slash() {
        assert_eq!(normalize_separators(r"src\a\b.rs"), "src/a/b.rs");
        assert_eq!(normalize_separators("src/a/b.rs"), "src/a/b.rs");
        assert_eq!(to_slash(Path::new("src").join("a").as_path()), "src/a");
    }

    // @req(CP-66)
    #[test]
    fn verbatim_prefixes_are_stripped_only_when_meaning_is_kept() {
        assert_eq!(strip_verbatim(r"\\?\C:\repo\src"), r"C:\repo\src");
        assert_eq!(strip_verbatim("\\\\?\\c:\\"), "c:\\");
        assert_eq!(strip_verbatim(r"\\?\C:"), "C:\\");
        assert_eq!(strip_verbatim(r"\\?\UNC\srv\share\x"), r"\\srv\share\x");
        assert_eq!(strip_verbatim("//?/C:/repo"), "C:/repo");
        // Unchanged: not verbatim, or would change meaning without it.
        for s in [
            r"C:\repo",
            r"\\srv\share",
            r"\\.\pipe\x",
            r"\\?\Volume{0a1b}\x",
            r"\\?\GLOBALROOT\Device\x",
            r"\\?\UNC\srv",
            r"\\?\C:\repo\con.py",
            r"\\?\C:\repo\trailing.",
            r"\\?\C:\repo\trailing ",
            r"\\?\C:\repo\..\x",
            r"\\?\C:\a?b",
            r"\\?\Cfoo",
        ] {
            assert_eq!(strip_verbatim(s), s, "{s}");
        }
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        assert_eq!(strip_verbatim(&long), long);
    }

    // @req(CP-66)
    #[test]
    fn reserved_device_names_are_recognised_in_any_case_and_with_extensions() {
        for n in [
            "CON",
            "con",
            "Con.py",
            "aux.rs",
            "AUX.tar.gz",
            "nul",
            "NUL.txt",
            "prn",
            "COM1",
            "com9.log",
            "LPT1",
            "lpt9.c",
            "COM0",
            "com¹",
            "LPT³.txt",
            "CONIN$",
            "conout$",
            "con ",
            "con.",
            "CON .txt",
        ] {
            assert!(is_reserved_windows_name(n), "{n} should be reserved");
        }
        for n in [
            "console.py",
            "auxiliary.rs",
            "null",
            "com10",
            "lpt",
            "com",
            "comA",
            "xcon",
            "",
            "con_",
            "nul-1",
            ".con",
        ] {
            assert!(!is_reserved_windows_name(n), "{n} should not be reserved");
        }
        assert!(has_reserved_windows_component("tests/fixtures/aux.rs"));
        assert!(has_reserved_windows_component(r"a\CON\b.py"));
        assert!(!has_reserved_windows_component("src/console/main.rs"));
    }

    // @req(CP-66)
    #[test]
    fn portable_relative_paths_reject_every_root_prefix_and_parent() {
        for ok in ["src/a.rs", r"src\a.rs", "a", "a/./b", "dir/..x/y", "x.."] {
            assert!(is_portable_relative(ok), "{ok}");
        }
        for bad in [
            "",
            " ",
            "/etc/passwd",
            r"\windows",
            r"C:\x",
            "C:/x",
            "C:x",
            "c:",
            r"\\srv\share\x",
            r"\\?\C:\x",
            r"\\.\pipe\x",
            "../x",
            r"a\..\..\x",
            "a/../../x",
            "..",
            "a\0b",
        ] {
            assert!(!is_portable_relative(bad), "{bad:?}");
        }
    }

    // @req(CP-66)
    #[test]
    fn root_prefix_stripping_handles_drives_unc_verbatim_and_case() {
        let s = |r: &str, p: &str, ci: bool| strip_root_prefix(r, p, ci);
        assert_eq!(
            s("/repo", "/repo/src/a.rs", false).as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(s("/repo", "/repo", false).as_deref(), Some(""));
        assert_eq!(s("/repo", "/repository/a", false), None);
        assert_eq!(
            s("/repo/", "/repo//src/./a", false).as_deref(),
            Some("src/a")
        );
        assert_eq!(
            s(r"C:\Repo", r"C:\Repo\src\a.rs", false).as_deref(),
            Some("src/a.rs")
        );
        // Drive letters ignore case always; components only when asked.
        assert_eq!(s(r"c:\Repo", r"C:\Repo\a", false).as_deref(), Some("a"));
        assert_eq!(s(r"C:\Repo", r"C:\REPO\a", false), None);
        assert_eq!(s(r"C:\Repo", r"C:\REPO\a", true).as_deref(), Some("a"));
        // Verbatim and plain forms of one path agree.
        assert_eq!(
            s(r"C:\repo", r"\\?\C:\repo\src\a.rs", true).as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(
            s(r"\\?\UNC\srv\share\repo", r"\\SRV\Share\repo\x", true).as_deref(),
            Some("x")
        );
        // Never inside: another drive, another share, drive-relative, `..`.
        assert_eq!(s(r"C:\repo", r"D:\repo\x", true), None);
        assert_eq!(s(r"\\srv\a\repo", r"\\srv\b\repo\x", true), None);
        assert_eq!(s(r"C:\repo", r"C:repo\x", true), None);
        assert_eq!(s(r"C:\repo", r"C:\repo\..\etc", true), None);
        assert_eq!(s(r"C:\repo", r"\repo\x", true), None);
        assert_eq!(s("/repo", "repo/x", false), None);
    }

    // @req(CP-66)
    #[test]
    fn case_collisions_are_found_and_resolved_deterministically() {
        let paths = vec![
            "src/b.rs".to_string(),
            "src/A.rs".to_string(),
            "src/a.rs".to_string(),
            r"SRC\a.rs".to_string(),
        ];
        assert_eq!(
            case_collisions(&paths),
            vec![vec![
                "SRC\\a.rs".to_string(),
                "src/A.rs".to_string(),
                "src/a.rs".to_string()
            ]]
        );
        let mut rev = paths.clone();
        rev.reverse();
        let kept = dedup_case_insensitive(&paths);
        assert_eq!(kept, dedup_case_insensitive(&rev));
        assert_eq!(kept, vec!["SRC\\a.rs".to_string(), "src/b.rs".to_string()]);
        assert!(case_collisions(&["a", "b"]).is_empty());
    }

    // @req(CP-66)
    #[test]
    fn a_collision_keeps_the_spelling_on_disk_or_the_first() {
        let set = |v: &[&str]| {
            v.iter()
                .map(|s| s.to_string())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let listed = set(&["src/A.rs", "src/a.rs", "src/b.rs", "x/Y", "x/y"]);
        let disk = set(&["src/a.rs", "src/b.rs"]);
        assert_eq!(
            resolve_case_collisions(&listed, &disk),
            set(&["src/a.rs", "src/b.rs", "x/Y"])
        );
        // A case-sensitive volume has both on disk: both are kept.
        let both = set(&["src/A.rs", "src/a.rs"]);
        assert_eq!(resolve_case_collisions(&both, &both), both);
    }

    // @req(CP-66)
    #[test]
    fn filesystem_helpers_agree_with_the_platform() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("src")).unwrap();
        std::fs::write(d.path().join("src/a.rs"), "x").unwrap();
        let root = canonicalize(d.path()).unwrap();
        // No verbatim prefix leaks out of `canonicalize`.
        assert!(!root.to_string_lossy().starts_with("\\\\?\\"), "{root:?}");
        let file = canonicalize(d.path().join("src").join("a.rs")).unwrap();
        assert_eq!(to_repo_relative(&root, &file).as_deref(), Some("src/a.rs"));
        assert!(is_inside(&root, &file));
        assert!(!is_inside(&root.join("src"), &root));
        assert_eq!(to_repo_relative(&root.join("src"), &root), None);
        assert_eq!(
            is_reserved_on_this_platform(Path::new("x/aux.rs")),
            cfg!(windows)
        );
        assert!(!is_reserved_on_this_platform(Path::new("x/auxiliary.rs")));
        assert_eq!(read_to_string(&file).unwrap(), "x");
        if cfg!(windows) {
            // Refused, never opened: reading `con` would block on the console.
            let e = read_to_string(&d.path().join("con.py")).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    // @req(CP-66)
    #[test]
    fn canonical_verbatim_paths_compare_inside_whatever_their_length_or_names() {
        let root = r"\\?\C:\repo";
        let long = format!(r"\\?\C:\repo\{}\{}.rs", "d".repeat(150), "f".repeat(120));
        assert_eq!(
            strip_root_prefix(&strip_verbatim(root), &strip_verbatim(&long), true).as_deref(),
            Some(format!("{}/{}.rs", "d".repeat(150), "f".repeat(120)).as_str())
        );
        for (p, rel) in [
            (r"\\?\C:\repo\aux", "aux"),
            (r"\\?\C:\repo\src\x.", "src/x."),
            (r"\\?\C:\repo\a b \x", "a b /x"),
            (r"\\?\UNC\srv\share\repo\x", "x"),
        ] {
            let r = if p.contains("UNC") {
                r"\\srv\share\repo"
            } else {
                root
            };
            assert_eq!(strip_root_prefix(r, p, true).as_deref(), Some(rel), "{p}");
        }
        // Still never inside: another drive, share, or a `..`.
        assert_eq!(strip_root_prefix(root, r"\\?\D:\repo\x", true), None);
        assert_eq!(strip_root_prefix(root, r"\\?\C:\repo\..\x", true), None);
        // A plain string of exactly 260 characters is not de-verbatimised.
        let at = format!(r"\\?\C:\{}", "a".repeat(257));
        assert_eq!(strip_verbatim(&at), at.as_str());
    }

    // @req(CP-66)
    #[test]
    fn case_folding_is_ascii_only_and_dotdot_is_never_inside() {
        assert_eq!(
            strip_root_prefix(r"C:\Work\K", r"c:\work\k\x", true).as_deref(),
            Some("x")
        );
        // Kelvin sign and Angstrom sign are distinct from k and å on NTFS.
        assert_eq!(
            strip_root_prefix(r"C:\work\k", "C:\\work\\\u{212A}\\secret", true),
            None
        );
        assert_eq!(
            strip_root_prefix("C:\\work\\\u{e5}", "C:\\work\\\u{212B}\\s", true),
            None
        );
        assert!(!is_inside(
            Path::new("/repo"),
            Path::new("/repo/../etc/passwd")
        ));
        assert!(is_inside(Path::new("/repo"), Path::new("/repo/src/a.rs")));
    }
}
