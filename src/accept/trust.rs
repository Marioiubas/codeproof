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
use std::ffi::OsString;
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

/// How many links a path may go through, as many as Linux allows.
const MAX_LINKS: usize = 40;

/// Follows `path` one link at a time: any link of a chain can lead
/// elsewhere, not only one that `path` itself names (1.0.0-rc.6 review).
fn place(repo: &Path, path: &Path) -> Result<Place> {
    let parts = |p: &Path| -> Vec<OsString> {
        let parts = p.components().map(|c| c.as_os_str().to_os_string());
        parts.collect::<Vec<_>>().into_iter().rev().collect()
    };
    let mut rest = parts(&std::path::absolute(path)?);
    let mut links = Vec::new();
    let mut hops = 0;
    // Goes through no link.
    let mut at = PathBuf::new();
    while let Some(part) = rest.pop() {
        match Path::new(&part).components().next() {
            Some(Component::ParentDir) => {
                at.pop();
                continue;
            }
            Some(Component::CurDir) | None => continue,
            Some(Component::Prefix(_) | Component::RootDir) => {
                at.push(&part);
                continue;
            }
            Some(Component::Normal(_)) => {}
        }
        let next = at.join(&part);
        if !std::fs::symlink_metadata(&next).is_ok_and(|m| m.file_type().is_symlink()) {
            at = next;
            continue;
        }
        hops += 1;
        if hops > MAX_LINKS {
            bail!("{} goes through too many links", path.display());
        }
        links.extend(within(repo, &resolved(&at).join(&part)));
        let target = std::fs::read_link(&next)
            .with_context(|| format!("Failed to read the link {}", next.display()))?;
        rest.extend(parts(&target));
    }
    Ok(Place {
        links,
        file: within(repo, &resolved(&at)),
    })
}

/// What a file was before the change.
enum Before {
    Content(Vec<u8>),
    /// There was nothing.
    Absent,
    /// There was one whose name differs in letter case, and what that was.
    Respelled(String),
    /// There was something whose content cannot be read, and what it was.
    Unknown(String),
}

/// The entries of a log. A checkout may end its lines in another way than
/// the commit does.
fn entries(log: &[u8]) -> impl Iterator<Item = &[u8]> {
    log.split(|b| *b == b'\n')
        .map(|line| line.trim_ascii())
        .filter(|line| !line.is_empty())
}

/// Whether two contents are the same but for how their lines end.
fn same(a: &[u8], b: &[u8]) -> bool {
    let lines = |t: &[u8]| -> Vec<Vec<u8>> {
        t.split(|b| *b == b'\n')
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l).to_vec())
            .collect()
    };
    a == b || lines(a) == lines(b)
}

/// Whether `log` begins with everything in `before`.
fn holds(log: &[u8], before: &[u8]) -> bool {
    let mut now = entries(log);
    entries(before).all(|e| now.next() == Some(e))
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

    /// Whether `rel` is not what it was at the base, whatever git says. Git
    /// does not read a file whose size and time are those it noted, nor one
    /// that it was told to pass over, so its list of changes can lack a file
    /// that was replaced (1.0.0-rc.6: a copy keeps the time on Windows).
    fn differs(&self, repo: &Path, rel: &str) -> Result<bool> {
        let Some(base) = &self.base else {
            return Ok(false);
        };
        let commit = crate::git::resolve_commit(repo, base)?;
        Ok(match self.at_commit(repo, &commit, rel)? {
            Before::Content(before) => {
                !std::fs::read(repo.join(rel)).is_ok_and(|now| same(&now, &before))
            }
            // Git lists what is new, unless it ignores it. A checkout keeps
            // the case of a directory that is there.
            Before::Absent | Before::Respelled(_) => false,
            Before::Unknown(_) => true,
        })
    }

    /// The file in the repository that `path` names, if the change touches
    /// it. An error when only a link to it was touched.
    fn touched(&self, what: &str, path: &Path) -> Result<Option<(PathBuf, String)>> {
        if self.changed.is_empty() && self.base.is_none() {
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
        let Some(file) = at.file else {
            return Ok(None);
        };
        let touched = self.touches(&file) || self.differs(&repo, &file)?;
        Ok(touched.then_some((repo, file)))
    }

    /// What `rel` was in `commit`. Followed into a submodule, at the commit
    /// it was at.
    fn at_commit(&self, repo: &Path, commit: &str, rel: &str) -> Result<Before> {
        let mut dir = repo.to_path_buf();
        let mut git: fn(&Path) -> std::process::Command = crate::git::hardened_git;
        let mut tree = commit.to_string();
        let mut parts = rel.split('/').peekable();
        let mut walked = String::new();
        while let Some(name) = parts.next() {
            // `<mode> <type> <id>` TAB `<name>` NUL
            let listed = run(git(&dir), &["ls-tree", "-z", "--full-tree", &tree])?;
            let listed = String::from_utf8_lossy(&listed).into_owned();
            let found: Vec<(&str, &str)> = listed
                .split('\0')
                .filter_map(|e| e.split_once('\t'))
                .filter(|(_, n)| n.to_lowercase() == name.to_lowercase())
                .collect();
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(name);
            let Some((meta, _)) = found.iter().find(|(_, n)| *n == name) else {
                // The same file to some systems.
                return Ok(match found.first() {
                    Some((_, n)) => Before::Respelled(format!("{walked} was spelled {n}")),
                    None => Before::Absent,
                });
            };
            let mut meta = meta.split(' ');
            let (mode, id) = (meta.next().unwrap_or(""), meta.nth(1).unwrap_or(""));
            let last = parts.peek().is_none();
            let top = dir.join(&walked);
            match mode {
                "120000" => return Ok(Before::Unknown(format!("{walked} was a link"))),
                "040000" if !last => tree = id.to_string(),
                "100644" | "100755" if last => {
                    return Ok(Before::Content(run(git(&dir), &["cat-file", "blob", id])?));
                }
                "160000" if last => {
                    return Ok(Before::Unknown(format!("{walked} was a submodule")));
                }
                "160000" => {
                    let there = std::fs::symlink_metadata(&top).is_ok_and(|m| m.is_dir())
                        && crate::git::is_own_work_tree(&top)
                        && run(
                            crate::git::hardened_git_in_submodule(&top),
                            &["cat-file", "-e", &format!("{id}^{{commit}}")],
                        )
                        .is_ok();
                    if !there {
                        return Ok(Before::Unknown(format!(
                            "{walked} was a submodule at {id}, which is not here"
                        )));
                    }
                    git = crate::git::hardened_git_in_submodule;
                    tree = id.to_string();
                    dir = top;
                    walked.clear();
                }
                // A directory in place of the file, or the reverse.
                _ => return Ok(Before::Absent),
            }
        }
        Ok(Before::Absent)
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
        let Some(base) = &self.base else {
            bail!(
                "{what} {} is touched by the change under review, and without --diff its earlier version is not known: {ADVICE}",
                path.display()
            );
        };
        let commit = crate::git::resolve_commit(&repo, base)?;
        let content = match self.at_commit(&repo, &commit, &rel)? {
            Before::Content(content) => content,
            Before::Absent => bail!(
                "{what} {} is brought in by the change under review, which must not choose what it is judged with: {ADVICE}",
                path.display()
            ),
            Before::Unknown(why) | Before::Respelled(why) => bail!(
                "{what} {} is touched by the change under review, and before it {why}: {ADVICE}",
                path.display()
            ),
        };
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
        let Some(base) = &self.base else {
            bail!(
                "--log {} is touched by the change under review, and without --diff its earlier version is not known: {ADVICE}",
                path.display()
            );
        };
        let commit = crate::git::resolve_commit(&repo, base)?;
        let before = match self.at_commit(&repo, &commit, &rel)? {
            Before::Content(before) => before,
            // One that was not there holds nothing that could be missed.
            Before::Absent => return Ok(()),
            Before::Unknown(why) | Before::Respelled(why) => bail!(
                "--log {} is touched by the change under review, and before it {why}, so what the log held is not known: {ADVICE}",
                path.display()
            ),
        };
        let now = match std::fs::read(path) {
            Ok(now) => now,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to read {}", path.display()));
            }
        };
        if holds(&now, &before) {
            return Ok(());
        }
        // The base has moved on since the branch left it.
        let left = run(
            crate::git::hardened_git(&repo),
            &["merge-base", &commit, "HEAD"],
        );
        let left = String::from_utf8_lossy(&left.unwrap_or_default())
            .trim()
            .to_string();
        let behind = !left.is_empty()
            && left != commit
            && match self.at_commit(&repo, &left, &rel)? {
                Before::Content(then) => holds(&now, &then) && holds(&before, &then),
                Before::Absent => true,
                Before::Unknown(_) | Before::Respelled(_) => false,
            };
        if behind {
            bail!(
                "--log {} lacks entries that it has at {base}, because this branch is behind {base}: bring the branch up to date, or {ADVICE}",
                path.display()
            );
        }
        bail!(
            "--log {} does not hold what it held before the change under review: entries were removed or rewritten. {ADVICE}",
            path.display()
        );
    }
}

fn run(mut git: std::process::Command, args: &[&str]) -> Result<Vec<u8>> {
    let o = git.args(args).output()?;
    if !o.status.success() {
        bail!("git {} failed", args.join(" "));
    }
    Ok(o.stdout)
}

const ADVICE: &str = "keep the gate's keys, lists and log outside the repository";
