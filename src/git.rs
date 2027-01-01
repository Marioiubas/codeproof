//! Hardened `git` invocation for repositories CodeProof does not trust.
//!
//! The repository under verification controls its own `.git/config` and
//! `.gitattributes`. Running plain `git status` or `git diff` there can execute
//! repository-chosen commands: `core.fsmonitor`, clean/smudge/process filter
//! drivers, external diff and textconv drivers, hooks, lazy-fetch remote
//! helpers, and the program that checks signatures. Every git call CodeProof
//! makes goes through [`hardened_git`], which neutralises each of those before
//! git runs.
//!
//! A submodule has a configuration of its own, and `git status` or `git diff`
//! in the superproject starts another git inside it that inherits none of the
//! overrides. Those calls therefore pass [`IGNORE_SUBMODULE_TREES`], and
//! [`dirty_submodules`] reads each submodule through its own [`hardened_git`]
//! (1.0.0-rc.2 audit).

use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Config overrides applied to every git invocation.
const BASE_OVERRIDES: &[&str] = &[
    "core.fsmonitor=false",
    // Without these an edit that keeps a file's size and time is no edit
    // (1.0.0-rc.14); with them git may only read more files.
    "core.checkStat=default",
    "core.trustctime=true",
    "core.hooksPath=/dev/null",
    "core.pager=cat",
    "protocol.allow=never",
    "diff.external=",
    "core.quotePath=false",
    "diff.ignoreSubmodules=dirty",
    // `git log` checks signatures with the program that `gpg.program` names
    // (1.0.0-rc.15).
    "log.showSignature=false",
];

/// Required on every `git status` and `git diff`: keeps git from starting
/// another git inside a submodule's work tree, where that submodule's own
/// configuration could run commands. On the command line it also overrides
/// `ignore = all` in `.gitmodules`, so a changed submodule commit is always
/// reported. Uncommitted edits inside submodules: [`dirty_submodules`].
pub const IGNORE_SUBMODULE_TREES: &str = "--ignore-submodules=dirty";

/// How deep nested submodules are followed.
const MAX_SUBMODULE_DEPTH: usize = 16;

/// Builds a `git` command for `root` with repository-controlled execution hooks disabled.
///
/// Filter drivers are overridden through `GIT_CONFIG_COUNT` /
/// `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, not `-c key=value`: `-c`
/// splits at the first `=`, so a driver whose name contains one
/// (`filter.x=y.clean`, selected by `filter=x=y` in `.gitattributes`) would
/// be overridden under the wrong key and still run (1.0.0-rc.1 audit).
///
/// Driver names are bytes, not text: decoding `ev\xffil` lossily would
/// override a driver of another name (1.0.0-rc.2 audit). When the drivers
/// cannot be listed or a name cannot be passed on (invalid UTF-8 on
/// Windows), the command is made to fail rather than run unprotected.
pub fn hardened_git(root: &Path) -> Command {
    hardened(root, None)
}

/// [`hardened_git`] inside the submodule at `dir`. Git asks who owns a
/// submodule only when it is started there itself, not when the superproject
/// looks into it, so a CI job lists just the superproject in
/// `safe.directory`. `dir` is trusted as far as its superproject is: its
/// configuration is disarmed in the same way.
pub fn hardened_git_in_submodule(dir: &Path) -> Command {
    hardened(dir, dir.canonicalize().ok().as_deref())
}

fn hardened(root: &Path, owned: Option<&Path>) -> Command {
    let mut cmd = base_command(root, owned);
    // Listed with the same ownership exception, or the drivers of a
    // submodule git then reads would be missed.
    let Some(names) = configured_filter_drivers(root, owned) else {
        // git refuses to start: "bogus count in GIT_CONFIG_COUNT".
        cmd.env("GIT_CONFIG_COUNT", "filter-drivers-unknown");
        return cmd;
    };
    let overrides = filter_overrides(&names);
    cmd.env("GIT_CONFIG_COUNT", overrides.len().to_string());
    for (i, (key, value)) in overrides.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key)
            .env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    cmd
}

/// The `(key, value)` pairs that disable every named filter driver.
fn filter_overrides(names: &[OsString]) -> Vec<(OsString, &'static str)> {
    let mut out = Vec::new();
    for name in names {
        for (key, value) in [
            ("clean", ""),
            ("smudge", ""),
            ("process", ""),
            ("required", "false"),
        ] {
            let mut k = OsString::from("filter.");
            k.push(name);
            k.push(".");
            k.push(key);
            out.push((k, value));
        }
    }
    out
}

/// The bytes git printed as an OS string, or `None` where the platform
/// cannot represent them exactly.
pub(crate) fn exact_os_string(bytes: &[u8]) -> Option<OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(OsStr::from_bytes(bytes).to_os_string())
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(bytes)
            .ok()
            .map(|s| OsStr::new(s).to_os_string())
    }
}

fn base_command(root: &Path, owned: Option<&Path>) -> Command {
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
    // What the clone was told to read in place of an object, or to take for a
    // commit's parents, is no part of the history: whoever can write a ref
    // (the tests of the change itself) could give the base another content
    // (1.0.0-rc.9 audit). No file is called so; git warns of an empty one.
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null/none");
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        // Unlike `protocol.allow`, a repository's own `protocol.ext.allow`
        // cannot override this list; no protocol is called "none".
        .env("GIT_ALLOW_PROTOCOL", "none");
    for o in BASE_OVERRIDES {
        cmd.arg("-c").arg(o);
    }
    if let Some(dir) = owned {
        let mut o = OsString::from("safe.directory=");
        o.push(git_path(dir));
        cmd.arg("-c").arg(o);
    }
    cmd
}

/// `dir` as git spells it: without Windows' verbatim prefix, with `/`.
fn git_path(dir: &Path) -> OsString {
    if cfg!(windows) {
        let s = dir.to_string_lossy().replace('\\', "/");
        return s.strip_prefix("//?/").unwrap_or(&s).into();
    }
    dir.as_os_str().to_os_string()
}

/// Lists every filter driver name configured in any scope visible from
/// `root`, or `None` when git could not say or a name cannot be represented.
///
/// `git config` only reads configuration; it never runs filters, hooks or
/// fsmonitor, so it is safe to call before the overrides exist.
fn configured_filter_drivers(root: &Path, owned: Option<&Path>) -> Option<Vec<OsString>> {
    // Every name, matched here: git's own regular expressions follow the
    // locale, and `.` need not match a byte that is not valid UTF-8.
    let out = base_command(root, owned)
        .args(["config", "-z", "--includes", "--name-only", "--list"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    // NUL-separated: a subsection name may hold any byte but NUL and newline.
    let mut names = Vec::new();
    for key in out.stdout.split(|b| *b == 0) {
        let Some(rest) = key.strip_prefix(b"filter.") else {
            continue;
        };
        let Some(dot) = rest.iter().rposition(|b| *b == b'.') else {
            continue;
        };
        names.push(exact_os_string(&rest[..dot])?);
    }
    names.sort();
    names.dedup();
    Some(names)
}

/// The submodules under `root` (paths relative to it, as git prints them)
/// whose work tree has uncommitted changes, including untracked files and
/// changes in nested submodules. Each is read through its own
/// [`hardened_git_in_submodule`]. A submodule that cannot be read counts as
/// changed.
pub fn dirty_submodules(root: &Path) -> Result<Vec<String>> {
    dirty_submodules_at(root, hardened_git(root), 0)
}

/// `git` is a command that runs in `root`.
fn dirty_submodules_at(root: &Path, mut git: Command, depth: usize) -> Result<Vec<String>> {
    let out = git
        .args(["ls-files", "--stage", "-z"])
        .output()
        .context("Failed to invoke `git ls-files --stage`")?;
    if !out.status.success() {
        anyhow::bail!(
            "`git ls-files --stage` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut dirty = Vec::new();
    for entry in out.stdout.split(|b| *b == 0) {
        // `160000 <commit> <stage>\t<path>`
        if !entry.starts_with(b"160000 ") {
            continue;
        }
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let raw = &entry[tab + 1..];
        let shown = String::from_utf8_lossy(raw).into_owned();
        let dir = exact_os_string(raw).map(|p| root.join(PathBuf::from(p)));
        let changed = match dir {
            // Not checked out: there is no work tree to differ.
            Some(d) if std::fs::symlink_metadata(d.join(".git")).is_err() => false,
            Some(d) => depth >= MAX_SUBMODULE_DEPTH || submodule_is_dirty(root, &d, depth),
            None => true,
        };
        if changed {
            dirty.push(shown);
        }
    }
    dirty.sort();
    dirty.dedup();
    Ok(dirty)
}

/// Which files under a directory git tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tracked {
    /// The directory is in no repository.
    NoRepository,
    /// It is in one, but git could not list its files: it is not installed,
    /// or it refuses a repository another user owns.
    Unknown(String),
    /// Relative to the directory, those of checked-out submodules included.
    Files(Vec<PathBuf>),
}

impl Tracked {
    /// The listed files; empty unless git listed them.
    pub fn files(&self) -> &[PathBuf] {
        match self {
            Tracked::Files(f) => f,
            _ => &[],
        }
    }
}

/// The files under `root` that git tracks.
///
/// An ignore pattern says what git should not start tracking, never that a
/// committed file is not part of the project: a walk that honours
/// `.gitignore`, or leaves out build directories, must add these back, or a
/// one-line commit hides any source. All of them, not those git calls
/// ignored: other readers of `.gitignore` match more than git does (they
/// expand `{a,b}` and follow a linked ignore file; 1.0.0-rc.3 audit).
pub fn tracked_files(root: &Path) -> Tracked {
    let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let in_repository = |dir: &Path| {
        dir.ancestors()
            .any(|a| std::fs::symlink_metadata(a.join(".git")).is_ok())
    };
    let mut files = Vec::new();
    match list_tracked(root, hardened_git(root), Path::new(""), 0, &mut files) {
        Ok(()) => Tracked::Files(files),
        // A linked directory can lead into a repository, too.
        Err(_)
            if !in_repository(&absolute)
                && !root.canonicalize().is_ok_and(|real| in_repository(&real)) =>
        {
            Tracked::NoRepository
        }
        Err(e) => Tracked::Unknown(format!("{e:#}")),
    }
}

/// The symbolic links under `root` that git tracks, relative to it, those of
/// checked-out submodules included.
pub fn tracked_links(root: &Path) -> Result<Vec<PathBuf>> {
    let mut links = Vec::new();
    let git = hardened_git(root);
    list_entries(root, git, Path::new(""), 0, &mut |mode, path| {
        if mode == b"120000" {
            links.push(path);
        }
    })?;
    Ok(links)
}

/// The files under `root` git neither tracks nor ignores. Empty when git
/// cannot say, or outside a repository.
pub fn unignored_files(root: &Path) -> Vec<PathBuf> {
    others(root, &[])
}

/// The files under `root` that git ignores each by itself, not those of a
/// directory that it ignores as a whole. Empty as [`unignored_files`] is.
pub fn ignored_files(root: &Path) -> Vec<PathBuf> {
    let mut found = others(root, &["--ignored", "--directory"]);
    found.retain(|p| !p.as_os_str().to_string_lossy().ends_with('/'));
    found
}

fn others(root: &Path, more: &[&str]) -> Vec<PathBuf> {
    let out = hardened_git(root)
        .args(["ls-files", "-z", "--others", "--exclude-standard"])
        .args(more)
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return Vec::new();
    };
    out.stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .filter_map(|p| exact_os_string(p).map(PathBuf::from))
        .collect()
}

/// Whether the directory `name` in `parent` holds only files git ignores.
/// `None` when git cannot say, or outside a repository.
///
/// A file committed as `HEAD`, with `objects` and `refs` beside it or where a
/// `commondir` says, makes git take a directory for a repository of its own,
/// which knows none of the project's files: with one above `name`, the answer
/// is no (1.0.0-rc.4 audit).
pub fn holds_only_ignored(parent: &Path, name: &OsStr) -> Option<bool> {
    let from = crate::paths::canonicalize(parent).ok()?;
    for dir in from.ancestors() {
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            break;
        }
        if std::fs::symlink_metadata(dir.join("HEAD")).is_ok() {
            return Some(false);
        }
    }
    let out = hardened_git(parent)
        .args([
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
        ])
        .arg(name)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout.is_empty())
}

fn list_tracked(
    dir: &Path,
    git: Command,
    prefix: &Path,
    depth: usize,
    files: &mut Vec<PathBuf>,
) -> Result<()> {
    list_entries(dir, git, prefix, depth, &mut |_, path| files.push(path))
}

/// Calls `each` with the mode and the path of every file that git tracks.
fn list_entries(
    dir: &Path,
    mut git: Command,
    prefix: &Path,
    depth: usize,
    each: &mut dyn FnMut(&[u8], PathBuf),
) -> Result<()> {
    let out = git
        .args(["ls-files", "-s", "-z", "--cached"])
        .output()
        .context("git could not be started")?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("{}", why.lines().next().unwrap_or("git failed").trim());
    }
    for entry in out.stdout.split(|b| *b == 0) {
        // `<mode> <object> <stage>\t<path>`
        let Some(tab) = entry.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let rel = exact_os_string(&entry[tab + 1..])
            .map(PathBuf::from)
            .context("a tracked file has a name this platform cannot hold")?;
        let mode = entry.split(|b| *b == b' ').next().unwrap_or_default();
        if mode != b"160000" {
            each(mode, prefix.join(rel));
            continue;
        }
        let sub = dir.join(&rel);
        if std::fs::symlink_metadata(sub.join(".git")).is_err() {
            continue;
        }
        let at = prefix.join(&rel);
        if depth >= MAX_SUBMODULE_DEPTH || !is_own_work_tree(&sub) {
            anyhow::bail!("the submodule {} could not be read", at.display());
        }
        let git = hardened_git_in_submodule(&sub);
        list_entries(&sub, git, &at, depth + 1, each)
            .with_context(|| format!("in the submodule {}", at.display()))?;
    }
    Ok(())
}

/// Whether git, started in `dir`, answers for `dir` itself: with a broken
/// `.git` there it would walk up and answer for the superproject instead.
pub(crate) fn is_own_work_tree(dir: &Path) -> bool {
    let top = hardened_git_in_submodule(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output();
    top.is_ok_and(|o| {
        o.status.success()
            && Path::new(String::from_utf8_lossy(&o.stdout).trim_end_matches(['\n', '\r']))
                .canonicalize()
                .is_ok_and(|t| dir.canonicalize().is_ok_and(|d| d == t))
    })
}

/// Whether the submodule at `dir`, a directory in the work tree at `root`,
/// has uncommitted changes, untracked files included.
pub fn submodule_has_edits(root: &Path, dir: &Path) -> bool {
    submodule_is_dirty(root, dir, 0)
}

fn submodule_is_dirty(root: &Path, dir: &Path, depth: usize) -> bool {
    if !is_own_work_tree(dir) || root.canonicalize().ok() == dir.canonicalize().ok() {
        return true;
    }
    let git = hardened_git_in_submodule;
    if !edited_paths(dir, git, &[]).is_ok_and(|edited| edited.is_empty()) {
        return true;
    }
    dirty_submodules_at(dir, hardened_git_in_submodule(dir), depth + 1)
        .map_or(true, |d| !d.is_empty())
}

/// An index that hides no file of the work tree. One marked with
/// `--assume-unchanged` or `--skip-worktree` git never looks at, and calls
/// unchanged whatever it holds.
pub(crate) struct OpenIndex {
    /// Makes a command that runs in the repository.
    git: fn(&Path) -> Command,
    copy: Option<tempfile::TempDir>,
    /// The files that had one.
    marked: HashSet<String>,
    /// Those that are marked to be skipped and are not there.
    absent: Vec<String>,
}

impl OpenIndex {
    /// The index of the repository at `top`, or a copy without these marks if
    /// it has any. A file that a sparse checkout leaves out keeps its own.
    pub(crate) fn new(top: &Path) -> Result<Self> {
        Self::with(top, hardened_git)
    }

    /// [`OpenIndex::new`] for a repository that `git` makes commands for.
    fn with(top: &Path, git: fn(&Path) -> Command) -> Result<Self> {
        let run = |git: &mut Command| -> Result<Vec<u8>> {
            let out = git.output().context("git could not be run")?;
            if !out.status.success() {
                anyhow::bail!(
                    "git could not read the marks in the index: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Ok(out.stdout)
        };
        let listed = run(git(top).args(["ls-files", "-v", "-z", "--full-name"]))?;
        let (mut marked, mut absent) = (Vec::new(), Vec::new());
        for entry in listed.split(|b| *b == 0) {
            // `<mark>` SPACE `<path>`
            let [mark, b' ', path @ ..] = entry else {
                continue;
            };
            let there = || {
                let path = exact_os_string(path).map(|p| top.join(p));
                path.is_none_or(|p| std::fs::symlink_metadata(p).is_ok())
            };
            let skipped = mark.eq_ignore_ascii_case(&b'S');
            if skipped && !there() {
                absent.push(String::from_utf8_lossy(path).into_owned());
            } else if skipped || mark.is_ascii_lowercase() {
                marked.extend_from_slice(path);
                marked.push(0);
            }
        }
        if marked.is_empty() {
            return Ok(Self {
                git,
                copy: None,
                marked: HashSet::new(),
                absent,
            });
        }
        let index = run(git(top).args(["rev-parse", "--git-path", "index"]))?;
        let index = index.strip_suffix(b"\n").unwrap_or(&index);
        let index = exact_os_string(index).context("the index has no name on this system")?;
        let names = marked.split(|b| *b == 0).filter(|n| !n.is_empty());
        let copy = Self {
            git,
            copy: Some(tempfile::tempdir()?),
            marked: names
                .map(|n| String::from_utf8_lossy(n).into_owned())
                .collect(),
            absent,
        };
        let (index, path) = (top.join(index), copy.path().context("no copy")?);
        // Git compares the content of a file that was written when the index
        // was, or later: its time and size alone may be those of before. Every
        // file is older than a copy, and than what `update-index` writes, so
        // the time of the index itself is put back on each.
        let written = std::fs::metadata(&index)?.modified()?;
        let as_old = || -> Result<()> {
            let file = std::fs::File::options().write(true).open(&path)?;
            Ok(file.set_modified(written)?)
        };
        std::fs::write(&path, std::fs::read(&index)?)?;
        as_old()?;
        for mark in ["--no-assume-unchanged", "--no-skip-worktree"] {
            run(copy
                .git(top)
                .args(["update-index", mark, "-z", "--stdin"])
                .stdin(input(&marked)?))?;
            as_old()?;
        }
        Ok(copy)
    }

    fn path(&self) -> Option<PathBuf> {
        self.copy.as_ref().map(|dir| dir.path().join("index"))
    }

    /// Whether `path` had a mark.
    pub(crate) fn marked(&self, path: &str) -> bool {
        self.marked.contains(path)
    }

    /// A command that runs at `top` and reads it.
    fn git(&self, top: &Path) -> Command {
        let mut git = (self.git)(top);
        self.use_in(&mut git);
        git
    }

    /// Makes `git` read it.
    pub(crate) fn use_in(&self, git: &mut Command) {
        if let Some(path) = self.path() {
            git.env("GIT_INDEX_FILE", path);
        }
    }
}

/// Splits `absent`, files of the work tree at `top` that git was told to skip
/// and that are not there, into those that a sparse checkout leaves out and
/// the others. The mark alone says nothing: whoever deletes a file can set it.
fn left_out(
    top: &Path,
    git: fn(&Path) -> Command,
    absent: Vec<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let ask = |args: &[&str]| -> Result<Vec<u8>> {
        Ok(git(top).args(args).output()?.stdout.trim_ascii().to_vec())
    };
    if absent.is_empty() || ask(&["config", "--bool", "core.sparseCheckout"])? != b"true" {
        return Ok((vec![], absent));
    }
    let mut names = absent.join("\0").into_bytes();
    names.push(0);
    let rules = git(top)
        .args(["sparse-checkout", "check-rules", "-z"])
        .stdin(input(&names)?)
        .output()?;
    if rules.status.success() {
        let there: HashSet<&[u8]> = rules.stdout.split(|b| *b == 0).collect();
        // A name that is not UTF-8 is not the one that git was asked about.
        let out = |p: &String| !there.contains(p.as_bytes()) && !p.contains('\u{fffd}');
        return Ok(absent.into_iter().partition(out));
    }
    // Git before 2.41 does not say.
    let file = ask(&["rev-parse", "--git-path", "info/sparse-checkout"])?;
    let file = exact_os_string(&file).context("git named no file of patterns")?;
    let any_case = ask(&["config", "--bool", "core.ignoreCase"])? == b"true";
    let cone = ask(&["config", "--bool", "core.sparseCheckoutCone"])? == b"true";
    let patterns = std::fs::read_to_string(top.join(file)).ok();
    let Some(patterns) = patterns.and_then(|text| sparse_patterns(&text, any_case)) else {
        return Ok((vec![], absent));
    };
    let out = |path: &String| {
        // A cone has every file at the top, whatever its patterns say.
        !(cone && !path.contains('/'))
            && !patterns
                .matched_path_or_any_parents(path, false)
                .is_ignore()
    };
    Ok(absent.into_iter().partition(out))
}

/// The patterns of a sparse checkout. They are those of a `.gitignore`, only
/// that what matches is there, and that a directory decides for what lies in it
/// unless the file is named itself. `None` where one has more than `*` and `?`
/// in it, which git may read in another way.
fn sparse_patterns(text: &str, any_case: bool) -> Option<ignore::gitignore::Gitignore> {
    let mut patterns = ignore::gitignore::GitignoreBuilder::new("");
    patterns.case_insensitive(any_case).ok()?;
    for line in text.lines() {
        if line.contains(['\\', '[', '\u{feff}']) {
            return None;
        }
        // Git knows no alternatives.
        let line = line.replace('{', "\\{").replace('}', "\\}");
        patterns.add_line(None, &line).ok()?;
    }
    patterns.build().ok()
}

/// The files that git tracks in the work tree at `top` and in its submodules,
/// and that a sparse checkout leaves out.
pub fn not_checked_out(top: &Path) -> Result<Vec<String>> {
    fn at(
        dir: &Path,
        git: fn(&Path) -> Command,
        prefix: &str,
        depth: usize,
        out: &mut Vec<String>,
    ) -> Result<()> {
        let absent = OpenIndex::with(dir, git)?.absent;
        let left_out = left_out(dir, git, absent)?.0;
        out.extend(left_out.iter().map(|path| format!("{prefix}{path}")));
        for rel in submodules_in(dir, git)? {
            let sub = dir.join(&rel);
            if depth < MAX_SUBMODULE_DEPTH && is_own_work_tree(&sub) {
                let prefix = format!("{prefix}{rel}/");
                at(&sub, hardened_git_in_submodule, &prefix, depth + 1, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    at(top, hardened_git, "", 0, &mut out)?;
    Ok(out)
}

/// The attributes that decide which bytes a checkout writes for a file. The
/// others (`diff`, `merge`, `export-ignore`, …) are about something else.
pub(crate) const CHECKOUT_ATTRIBUTES: [&str; 6] = [
    "text",
    "eol",
    "crlf",
    "working-tree-encoding",
    "ident",
    "filter",
];

/// Input for a git command, from a file: written to a pipe, a long one would
/// wait for git, and git for its output to be read.
pub(crate) fn input(bytes: &[u8]) -> Result<std::process::Stdio> {
    use std::io::{Seek, Write};
    let mut file = tempfile::tempfile()?;
    file.write_all(bytes)?;
    file.rewind()?;
    Ok(file.into())
}

/// The values of [`CHECKOUT_ATTRIBUTES`] for each of `paths`, in order. `git`
/// says where the attributes are read from; `args` are options of
/// `check-attr`.
pub(crate) fn checkout_attributes(
    mut git: Command,
    args: &[&str],
    paths: &[&[u8]],
) -> Result<Vec<[String; 6]>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let mut list = Vec::new();
    for p in paths {
        list.extend_from_slice(p);
        list.push(0);
    }
    let out = git
        .args(["check-attr", "-z", "--stdin"])
        .args(args)
        .args(CHECKOUT_ATTRIBUTES)
        .stdin(input(&list)?)
        .output()
        .context("git could not be run")?;
    if !out.status.success() {
        anyhow::bail!(
            "git check-attr failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    // `<path>` NUL `<attribute>` NUL `<value>` NUL
    let answers = out.stdout.split(|b| *b == 0);
    // Escaped: a value is any bytes, too.
    let values = answers.skip(2).step_by(3).map(|v| v.escape_ascii());
    let values: Vec<String> = values.map(|v| v.to_string()).collect();
    if values.len() != paths.len() * CHECKOUT_ATTRIBUTES.len() {
        anyhow::bail!("git check-attr did not answer for every path");
    }
    Ok(values.as_chunks::<6>().0.to_vec())
}

/// Those of `edited`, files that git calls changed in the work tree at `top`,
/// that are after all just as a checkout writes them. `git` makes a command
/// that runs there. Each path comes with the object id it had in the commit
/// it is compared with, if the index may have another one.
///
/// Git compares the content of a file when it cannot tell by its time: always
/// in a fresh clone, where both were written in the same second. It then runs
/// the filter that made the file, which [`hardened_git`] has switched off, so
/// that the text of a Git LFS file is compared with the pointer to it, and
/// every such file was a change (1.0.0-rc.8 audit). A file with CRLF line
/// ends that is committed as it is and has the attribute `text` differs from
/// itself in the same way.
///
/// So the files are written once more, by the same git, and compared. An LFS
/// file is known by the size and the SHA-256 in its pointer. What another
/// filter made cannot be judged without running it, and stays a change.
///
/// This is about the work tree alone: a file whose attributes here are not
/// those that the tracked `.gitattributes` give it stays a change, and so
/// does one whose content in the index or the commit is another.
pub(crate) fn as_checked_out(
    top: &Path,
    git: fn(&Path) -> Command,
    index: Option<&OpenIndex>,
    edited: &HashMap<String, Option<String>>,
) -> HashSet<String> {
    // Not known to be the same is changed.
    unedited(top, git, index, edited, false).unwrap_or_default()
}

/// Those of `paths` in the work tree at `top` that have the bytes a checkout
/// of the index gives them.
pub(crate) fn with_checked_out_bytes(top: &Path, paths: &[&str]) -> HashSet<String> {
    let paths = paths.iter().map(|p| (p.to_string(), None)).collect();
    unedited(top, hardened_git, None, &paths, true).unwrap_or_default()
}

/// With `all`, files on which no attribute is at work are compared as well.
fn unedited(
    top: &Path,
    git: fn(&Path) -> Command,
    index: Option<&OpenIndex>,
    edited: &HashMap<String, Option<String>>,
    all: bool,
) -> Result<HashSet<String>> {
    // Nearly every edited file is just that: only where attributes are at
    // work can git and the file differ over nothing.
    let mut paths: Vec<&str> = edited
        .keys()
        .map(String::as_str)
        .filter(|p| !p.contains(char::REPLACEMENT_CHARACTER))
        .collect();
    paths.sort_unstable();
    let names: Vec<&[u8]> = paths.iter().map(|p| p.as_bytes()).collect();
    let attributes = checkout_attributes(git(top), &[], &names)?;
    let converted = |v: &[String; 6]| {
        let absent = ["unspecified", "unset"];
        v[0] == "set" || v[1..].iter().any(|v| !absent.contains(&v.as_str()))
    };
    let of: HashMap<&str, &[String; 6]> = paths
        .iter()
        .copied()
        .zip(&attributes)
        .filter(|(_, v)| all || converted(v))
        .collect();
    let mut same = HashSet::new();
    if of.is_empty() {
        return Ok(same);
    }
    let staged = git(top)
        .args(["ls-files", "-s", "-z", "--full-name"])
        .output()?;
    let staged = String::from_utf8_lossy(&staged.stdout).into_owned();
    let trusted = git(top)
        .args(["config", "--bool", "core.fileMode"])
        .output()?;
    let trusted = trusted.stdout.trim_ascii() != b"false";
    let mut files = Vec::new();
    for entry in staged.split('\0') {
        // `<mode> <object> <stage>` TAB `<path>`
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let [mode, id, "0"] = meta.split(' ').collect::<Vec<_>>()[..] else {
            continue;
        };
        let known = edited.get(path);
        if of.contains_key(path)
            && known.is_some_and(|was| was.as_ref().is_none_or(|was| was == id))
            && std::fs::symlink_metadata(top.join(path))
                .is_ok_and(|m| m.is_file() && has_mode(&m, mode, trusted))
        {
            files.push(path);
        }
    }
    if files.is_empty() {
        return Ok(same);
    }
    // An ignored `.gitattributes` could say that any pointer is Git LFS's.
    let names: Vec<&[u8]> = files.iter().map(|p| p.as_bytes()).collect();
    let tracked = crate::accept::checkout::tracked_attributes(top, git, &names)?;
    let mut tracked = files.iter().zip(&tracked);
    let files: Vec<&str> = files
        .iter()
        .copied()
        .filter(|_| tracked.next().is_some_and(|(p, t)| t.contains(of[p])))
        .collect();
    if files.is_empty() {
        return Ok(same);
    }
    let dir = tempfile::tempdir()?;
    let mut prefix = OsString::from("--prefix=");
    prefix.push(dir.path());
    prefix.push("/");
    let list: Vec<u8> = files
        .iter()
        .flat_map(|p| [p, "\0"].concat().into_bytes())
        .collect();
    let mut write = git(top);
    // It writes no file that is marked to be skipped, and then fails.
    if let Some(index) = index {
        index.use_in(&mut write);
    }
    let written = write
        .args(["checkout-index", "-z", "--stdin"])
        .arg(prefix)
        .stdin(input(&list)?)
        .output()?;
    if !written.status.success() {
        anyhow::bail!("git checkout-index failed");
    }
    for path in files {
        let (now, clean) = (top.join(path), dir.path().join(path));
        let lfs = of[path][5] == "lfs";
        if same_file(&now, &clean)? || (lfs && is_lfs_content(&now, &clean)?) {
            same.insert(path.to_string());
        }
    }
    Ok(same)
}

/// Whether a file can be executed if and only if git records that. Without
/// `trusted` (`core.fileMode`) git does not look at the file's own bit, as on
/// a file system that has none.
fn has_mode(file: &std::fs::Metadata, mode: &str, trusted: bool) -> bool {
    #[cfg(unix)]
    if trusted {
        use std::os::unix::fs::PermissionsExt;
        return (file.permissions().mode() & 0o100 != 0) == (mode == "100755");
    }
    let _ = (file, trusted);
    mode.starts_with("100")
}

fn same_file(a: &Path, b: &Path) -> Result<bool> {
    Ok(std::fs::metadata(a)?.len() == std::fs::metadata(b)?.len()
        && std::fs::read(a)? == std::fs::read(b)?)
}

/// Whether `file` is the content that the Git LFS pointer in `pointer` names.
fn is_lfs_content(file: &Path, pointer: &Path) -> Result<bool> {
    let Some((oid, size)) = lfs_pointer(pointer)? else {
        return Ok(false);
    };
    Ok(size == std::fs::metadata(file)?.len() && content_id(file)? == (oid, size))
}

/// The SHA-256 and the size of the content of `file`.
fn content_id(file: &Path) -> Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut std::fs::File::open(file)?, &mut hash)?;
    Ok((hex::encode(hash.finalize()), size))
}

/// The SHA-256 and the size in the Git LFS pointer that `file` is, if it is
/// one.
fn lfs_pointer(file: &Path) -> Result<Option<(String, u64)>> {
    // As git-lfs writes one; longer ones it does not read either.
    if std::fs::metadata(file)?.len() > 1024 {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(std::fs::read(file)?) else {
        return Ok(None);
    };
    let [version, oid, size] = text.lines().collect::<Vec<_>>()[..] else {
        return Ok(None);
    };
    let (Some(oid), Some(size)) = (oid.strip_prefix("oid sha256:"), size.strip_prefix("size "))
    else {
        return Ok(None);
    };
    let is_hash = oid.len() == 64 && oid.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let known = version == "version https://git-lfs.github.com/spec/v1" && is_hash;
    Ok(size.parse().ok().filter(|_| known).map(|s| (oid.into(), s)))
}

/// For those of `paths` in the work tree at `top` that the tracked attributes
/// give to Git LFS: the SHA-256 and the size of the content, whether that lies
/// there or the pointer to it. Any other file with the text of one is that
/// text.
pub(crate) fn lfs_contents(top: &Path, paths: &[String]) -> Result<HashMap<String, String>> {
    let is_file = |p: &&String| std::fs::symlink_metadata(top.join(p)).is_ok_and(|m| m.is_file());
    let files: Vec<&String> = paths.iter().filter(is_file).collect();
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let names: Vec<&[u8]> = files.iter().map(|p| p.as_bytes()).collect();
    let read = crate::accept::checkout::tracked_attributes(top, hardened_git, &names)?;
    let of_lfs = files.into_iter().zip(read);
    of_lfs
        .filter(|(_, ways)| ways.iter().all(|attributes| attributes[5] == "lfs"))
        .map(|(path, _)| {
            let full = top.join(path);
            let (oid, size) = match lfs_pointer(&full)? {
                Some(pointer) => pointer,
                None => content_id(&full)?,
            };
            Ok((path.clone(), format!("{oid}\tsize:{size}")))
        })
        .collect()
}

/// The paths that `git status` with the options `more` names at `top`, without
/// those that are [`as_checked_out`]. Files that git was told not to look at
/// are looked at like any other ([`OpenIndex`]): with an edit hidden from it,
/// `verify` called a tree clean that was not its commit (1.0.0-rc.10 audit).
/// One that is not there is an edit too, unless it is [`left_out`].
fn edited_paths(top: &Path, git: fn(&Path) -> Command, more: &[&str]) -> Result<Vec<String>> {
    let mut index = OpenIndex::with(top, git)?;
    let args = ["status", "--porcelain=v1", "-z", IGNORE_SUBMODULE_TREES];
    let status = fields(index.git(top), &[&args[..], more].concat())?;
    let mut out = left_out(top, git, std::mem::take(&mut index.absent))?.1;
    let mut maybe = HashMap::new();
    let mut entries = status.iter();
    while let Some(e) = entries.next() {
        let Some((status, path)) = e.split_at_checked(3) else {
            continue;
        };
        if status.contains(['R', 'C']) {
            entries.next(); // the rename's source
        }
        if status == " M " {
            maybe.insert(path.to_string(), None);
        }
        out.push(path.to_string());
    }
    if !maybe.is_empty() {
        let same = as_checked_out(top, git, Some(&index), &maybe);
        out.retain(|p| !same.contains(p));
    }
    Ok(out)
}

/// The files of the work tree at `top` that git tracks and that differ from
/// `HEAD`, as paths from there, with those of its submodules. A submodule
/// that is at another commit, or cannot be read, is itself in the list.
/// CodeProof's own `.codeproof/` is left out.
pub fn tracked_edits(top: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    edits_at(top, hardened_git, "", 0, &mut out)?;
    Ok(without_own_files(out))
}

/// The files of the work tree at `top` that git neither tracks nor ignores,
/// as paths from there: also those in its submodules, and every file of a
/// repository that merely lies in it.
pub fn untracked_files(top: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    untracked_at(top, hardened_git, "", 0, &mut out)?;
    Ok(without_own_files(out))
}

fn without_own_files(mut paths: Vec<String>) -> Vec<String> {
    paths.retain(|path| !path.split('/').any(|c| c == ".codeproof"));
    paths.sort();
    paths.dedup();
    paths
}

/// The output of a git command, split at NUL.
fn fields(mut git: Command, args: &[&str]) -> Result<Vec<String>> {
    let o = git.args(args).output().context("git could not be run")?;
    if !o.status.success() {
        anyhow::bail!("git {} failed", args[0]);
    }
    let fields = o.stdout.split(|b| *b == 0).filter(|f| !f.is_empty());
    Ok(fields
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect())
}

/// The checked-out submodules of the work tree at `dir`.
fn submodules_in(dir: &Path, git: fn(&Path) -> Command) -> Result<Vec<String>> {
    let staged = fields(git(dir), &["ls-files", "--stage", "-z"])?;
    let links = staged.iter().filter(|e| e.starts_with("160000 "));
    let mut out: Vec<String> = links
        .filter_map(|e| Some(e.split_once('\t')?.1.to_string()))
        // One replaced by a link is an edit of the repository around it.
        .filter(|rel| std::fs::symlink_metadata(dir.join(rel)).is_ok_and(|m| m.is_dir()))
        .filter(|rel| std::fs::symlink_metadata(dir.join(rel).join(".git")).is_ok())
        .collect();
    out.dedup();
    Ok(out)
}

fn edits_at(
    dir: &Path,
    git: fn(&Path) -> Command,
    prefix: &str,
    depth: usize,
    out: &mut Vec<String>,
) -> Result<()> {
    let edited = edited_paths(dir, git, &["--untracked-files=no"])?;
    out.extend(edited.iter().map(|path| format!("{prefix}{path}")));
    for rel in submodules_in(dir, git)? {
        let (sub, at) = (dir.join(&rel), format!("{prefix}{rel}"));
        if depth >= MAX_SUBMODULE_DEPTH || !is_own_work_tree(&sub) {
            out.push(at);
            continue;
        }
        let git = hardened_git_in_submodule;
        edits_at(&sub, git, &format!("{at}/"), depth + 1, out)?;
    }
    Ok(())
}

fn untracked_at(
    dir: &Path,
    git: fn(&Path) -> Command,
    prefix: &str,
    depth: usize,
    out: &mut Vec<String>,
) -> Result<()> {
    let mut inside: Vec<(String, bool)> = submodules_in(dir, git)?
        .into_iter()
        .map(|rel| (rel, false))
        .collect();
    let args = ["ls-files", "-z", "--others", "--exclude-standard"];
    for rel in fields(git(dir), &args)? {
        // A repository of its own is listed as a directory.
        match rel.strip_suffix('/') {
            Some(nested) => inside.push((nested.to_string(), true)),
            None => out.push(format!("{prefix}{rel}")),
        }
    }
    for (rel, nested) in inside {
        let (sub, at) = (dir.join(&rel), format!("{prefix}{rel}"));
        if depth >= MAX_SUBMODULE_DEPTH || !is_own_work_tree(&sub) {
            anyhow::bail!("the repository {at} could not be read");
        }
        let git = hardened_git_in_submodule;
        if nested {
            let mut files = Vec::new();
            list_tracked(&sub, git(&sub), Path::new(&at), depth + 1, &mut files)?;
            out.extend(files.iter().map(|f| crate::paths::to_slash(f)));
        }
        untracked_at(&sub, git, &format!("{at}/"), depth + 1, out)?;
    }
    Ok(())
}

/// Whether the work tree containing `root` has uncommitted changes,
/// submodules included. `None` when git could not say.
pub fn is_dirty(root: &Path) -> Option<bool> {
    let (top, _) = top_and_prefix(root)?;
    if !edited_paths(&top, hardened_git, &[]).ok()?.is_empty() {
        return Some(true);
    }
    // `git status` answered for the whole work tree; the submodules must be
    // those of the whole work tree too, not only the ones below `root`.
    dirty_submodules(&top).ok().map(|d| !d.is_empty())
}

/// The files of the work tree at `top` of which only the mode, that is the
/// executable bit, differs from `HEAD`.
pub(crate) fn mode_only_edits(top: &Path) -> HashSet<String> {
    let args = ["diff", "--numstat", "-z", "--diff-filter=M", "--no-renames"];
    let more = ["--no-ext-diff", "--no-textconv", "--ignore-submodules=all"];
    let lines = fields(hardened_git(top), &[&args[..], &more, &["HEAD"]].concat());
    let none = |l: &String| l.strip_prefix("0\t0\t").map(String::from);
    lines.unwrap_or_default().iter().filter_map(none).collect()
}

/// The files that differ between two commits, as paths from `top`.
pub(crate) fn differ_between(top: &Path, (a, b): (&str, &str)) -> Result<Vec<String>> {
    let args = ["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff"];
    let more = ["--no-textconv", "--ignore-submodules=none", a, b, "--"];
    let files = fields(hardened_git(top), &[&args[..], &more].concat())?;
    Ok(without_own_files(files))
}

/// The top of the work tree that `root` lies in, and the path from there to
/// `root`: empty, or with a `/` at the end.
pub fn top_and_prefix(root: &Path) -> Option<(PathBuf, String)> {
    let ask = |what: &str| -> Option<Vec<u8>> {
        let answer = hardened_git(root)
            .args(["rev-parse", what])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let mut answer = answer.stdout;
        while matches!(answer.last(), Some(b'\n' | b'\r')) {
            answer.pop();
        }
        Some(answer)
    };
    let top = PathBuf::from(exact_os_string(&ask("--show-toplevel")?)?);
    let prefix = String::from_utf8_lossy(&ask("--show-prefix")?).into_owned();
    Some((top, prefix))
}

/// Resolves a user- or agent-supplied ref to a full commit id.
///
/// Refuses anything git could read as an option, so a value such as
/// `--output=/path` can never reach `git diff` as a flag, and a name that can
/// mean refs at different commits, or that a tag or branch only borrows (a
/// tag called `origin/main`): see `src/revision.rs`.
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
    crate::revision::resolve(root, reference)
}

/// What a change is compared with: the commit that `reference` names, or,
/// before the first commit, nothing at all for `HEAD` (as a pre-commit hook
/// asks for it).
pub fn resolve_base(root: &Path, reference: &str) -> Result<String> {
    let commit = resolve_commit(root, reference);
    if commit.is_ok() || reference.trim() != "HEAD" {
        return commit;
    }
    // Only a branch without a commit: any other `HEAD` that does not resolve
    // is a broken repository.
    let git = |args: &[&str]| {
        let out = hardened_git(root)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        Some((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
        ))
    };
    let unborn = git(&["symbolic-ref", "--quiet", "HEAD"]).is_some_and(|(found, branch)| {
        found && git(&["show-ref", "--verify", "--quiet", &branch]).is_some_and(|(there, _)| !there)
    });
    match git(&["hash-object", "-t", "tree", "--stdin"]) {
        Some((true, empty)) if unborn => Ok(empty),
        _ => commit,
    }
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
