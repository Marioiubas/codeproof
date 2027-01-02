//! Deployment gates: turn a policy evaluation into accept, block or escalate,
//! with policy protection and a signed decision record.
//!
//! Policy protection has two parts, both supplied by the pipeline rather than
//! by the change under evaluation:
//!
//! * `expected_policy_digest`: the digest the pipeline pinned. A policy file
//!   whose bytes differ is a block, so a change cannot loosen its own gate by
//!   editing the policy it is evaluated against.
//! * `changed_paths`: the files the change touches. Touching the policy file
//!   or any `[protect].paths` glob (golden data, gate configuration) is a
//!   block unless an approval signed by a separate key covers exactly those
//!   changes. So is anything else in the repository that decides which bytes
//!   a checkout gives such a file ([`super::checkout`]), and what a link at
//!   such a path leads to ([`super::links`]).
//!
//! Leaving either out is a warning, unless acceptance is strict (`strict` in
//! the policy or [`GateOptions::strict`], 1.0.0-rc.3): then it is a block,
//! as is evidence the evidence key did not sign.

use super::evidence::{
    AcceptanceReport, EvidenceIntegrity, EvidenceKind, Integrity, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use super::links::Links;
use super::policy::{LoadedPolicy, OnInconclusive, Policy, RuleOutcome, RuleResult, evaluate};
use crate::artifact::Inputs;
use crate::git::OpenIndex;
use crate::matcher::{Ahead, Folded, FoldedSet};
use crate::paths::PathExt as _;
use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 1.1.0 (1.0.0-rc.3) adds `protection.strict`.
pub const DECISION_SCHEMA_VERSION: &str = "1.2.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Accept,
    Block,
    Escalate,
}

impl Outcome {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Accept => "ACCEPT",
            Self::Block => "BLOCK",
            Self::Escalate => "ESCALATE",
        }
    }
    /// 0 accept, 1 block, 3 escalate (same codes as PASS/FAIL/INCONCLUSIVE).
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Accept => 0,
            Self::Block => 1,
            Self::Escalate => 3,
        }
    }
}

/// A signed approval for changes to protected paths.
///
/// Version 2 (v0.23) binds the approval to the content of every protected
/// file it covers, to the approver's name and to an expiry, so it can be
/// replayed neither for different bytes at the same paths nor after it
/// lapses. Version 1 approvals bind path names only and are refused unless
/// the policy sets `[protect] accept_v1_approvals = true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Approval {
    /// Format version; approvals written before v0.23 carry none and are v1.
    #[serde(default = "approval_v1")]
    pub version: u32,
    pub policy_digest: String,
    /// v1: `sha256:` over the sorted protected paths. v2: `sha256:` over one
    /// `path<TAB>sha256:<hex>` (or `path<TAB>deleted`) line per protected path.
    pub changes_digest: String,
    pub approved_by: String,
    /// The approval is void after this instant (v2 only; required there).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    pub key_id: String,
    pub signature_hex: String,
}

fn approval_v1() -> u32 {
    1
}

pub const APPROVAL_VERSION: u32 = 2;

impl Approval {
    /// The v1 signed message: policy and path names only.
    pub fn message(policy_digest: &str, changes_digest: &str) -> String {
        format!("codeproof-approval:v1:{policy_digest}:{changes_digest}")
    }

    /// The v2 signed message. A JSON array, so no field can forge a
    /// separator inside another.
    pub fn message_v2(
        policy_digest: &str,
        changes_digest: &str,
        approved_by: &str,
        expires_at: &Timestamp,
    ) -> String {
        serde_json::json!([
            "codeproof-approval:v2",
            policy_digest,
            changes_digest,
            approved_by,
            expires_at.to_string()
        ])
        .to_string()
    }

    /// The message this approval's signature must cover, by its version.
    pub fn signed_message(&self) -> std::result::Result<String, String> {
        match self.version {
            1 => Ok(Self::message(&self.policy_digest, &self.changes_digest)),
            2 => {
                let Some(exp) = &self.expires_at else {
                    return Err("the v2 approval has no expiry".into());
                };
                Ok(Self::message_v2(
                    &self.policy_digest,
                    &self.changes_digest,
                    &self.approved_by,
                    exp,
                ))
            }
            v => Err(format!("approval format version {v} is not supported")),
        }
    }
}

/// v1 changes digest: the sorted path names only.
pub fn changes_digest(paths: &[String]) -> String {
    let mut sorted = paths.to_vec();
    sorted.sort();
    sorted.dedup();
    format!("sha256:{}", sha256_hex(sorted.join("\n").as_bytes()))
}

/// v2 changes digest: each protected path with the digest of its content
/// under `root` after the change (`deleted` when it no longer exists; a
/// symlink is bound by its target, never followed).
pub fn content_changes_digest(root: &Path, paths: &[String]) -> Result<String> {
    let changes = ProtectedChanges {
        paths: paths.to_vec(),
        ..ProtectedChanges::default()
    };
    changes.digest(root)
}

/// The protected paths that a change touches, and those that are checked out
/// in another way because of it.
#[derive(Debug, Clone, Default)]
pub struct ProtectedChanges {
    /// All of them.
    pub paths: Vec<String>,
    pub checkout: super::checkout::CheckoutChanges,
    /// What was not looked at, and why.
    pub warnings: Vec<String>,
    /// Those of `paths` that only `checkout` names.
    only_checkout: std::collections::HashSet<String>,
    /// Those that only a link leads to, and the protected name that does.
    behind: std::collections::BTreeMap<String, String>,
    /// Why no link of the repository was read.
    unread: Option<String>,
    /// Why files count that no pattern and no link is known to name.
    unclear: Option<String>,
    /// Those that were no directories and are now.
    replaced: std::collections::HashSet<String>,
    /// What an approval binds of those that are links.
    links: super::links::Bound,
    /// Those that the commit or the index has with another content than the
    /// work tree, changed there as well, and which.
    apart: std::collections::HashMap<String, Vec<String>>,
}

impl ProtectedChanges {
    /// Looks for them in the repository at `root`. `base` is the commit that
    /// the change is compared with; without it (a list of changed paths),
    /// what an attributes file said before is not known.
    pub fn find(
        protect: &[String],
        policy_repo_path: Option<&str>,
        root: Option<&Path>,
        changed: &[String],
        submodules: &[String],
        base: Option<&str>,
    ) -> Result<Self> {
        let mut paths = protected_hits(protect, policy_repo_path, root, changed, submodules)?;
        let set = ProtectedSet::new(protect, policy_repo_path)?;
        let opened = match root {
            Some(root) => repo_toplevel(root).map_err(|e| format!("{e:#}")),
            None => Err("no repository was given".to_string()),
        };
        let here = || root.filter(|_| opened.is_ok());
        let links = match here() {
            Some(root) => Links::find(root, base, changed, &set)?,
            None => Links::default(),
        };
        // Not a word was said of it where git refuses the repository, and a
        // change of what a protected link leads to passed (1.0.0-rc.10 audit).
        let unread = opened.as_ref().err().filter(|_| !protect.is_empty());
        let first = |why: &String| why.lines().next().unwrap_or_default().to_string();
        let unread = unread.map(first).map(|why| format!(
            "the symbolic links of the repository were not read ({why}): a change of a file that a protected path leads to is not seen"
        ));
        let mut behind = std::collections::BTreeMap::new();
        {
            let known: std::collections::HashSet<&String> = paths.iter().collect();
            for c in changed.iter().map(|c| c.trim_start_matches("./")) {
                if let Some(name) = links.leading_to(c)
                    && !known.contains(&c.to_string())
                {
                    behind.insert(c.to_string(), name.to_string());
                }
            }
        }
        paths.extend(behind.keys().cloned());
        if links.unclear.is_some() {
            let known: std::collections::HashSet<String> = paths.iter().cloned().collect();
            let all = changed.iter().map(|c| c.trim_start_matches("./"));
            paths.extend(all.filter(|c| !known.contains(*c)).map(String::from));
        }
        let protected = |p: &str, m: bool| set.covers(p, m) || links.leading_to(p).is_some();
        let decided_by = |p: &str| links.decided_by(p);
        let decides =
            |c: &String| super::checkout::decides_checkout(c) || links.decided_by(c).is_some();
        let checkout = match (base, root) {
            (Some(base), Some(root)) => {
                super::checkout::changes(root, Some(base), changed, &protected, &decided_by)?
            }
            _ if !changed.iter().any(decides) => Default::default(),
            _ => match here() {
                Some(root) => {
                    super::checkout::changes(root, None, changed, &protected, &decided_by)?
                }
                // Which files there are is not known: the file that decides
                // counts itself where a protected one can lie below it.
                None => {
                    let known: std::collections::HashSet<&String> = paths.iter().collect();
                    let governs = |c: &&String| {
                        let below = super::checkout::governed_directory(c);
                        !known.contains(c) && below.is_some_and(|dir| set.reaches_below(&dir))
                    };
                    let more: Vec<String> = changed.iter().filter(governs).cloned().collect();
                    paths.extend(more);
                    Default::default()
                }
            },
        };
        let known: std::collections::HashSet<&String> = paths.iter().collect();
        let only_checkout: std::collections::HashSet<String> = checkout
            .files
            .iter()
            .filter(|f| !known.contains(&f.path))
            .map(|f| f.path.clone())
            .collect();
        paths.extend(
            checkout
                .files
                .iter()
                .filter(|f| only_checkout.contains(&f.path))
                .map(|f| f.path.clone()),
        );
        let apart = match (base, here()) {
            (Some(base), Some(root)) if !paths.is_empty() => {
                beside_work_tree(root, &crate::git::resolve_commit(root, base)?)?
            }
            _ => Default::default(),
        };
        let bound = links.bound(&paths, changed);
        let replaced = match (base, here()) {
            (Some(base), Some(root)) => replaced_by_directories(root, base, &paths, &set)?,
            _ => Default::default(),
        };
        Ok(Self {
            paths,
            replaced,
            checkout,
            warnings: links.warnings,
            only_checkout,
            behind,
            unread,
            unclear: links.unclear,
            links: bound,
            apart,
        })
    }

    /// What an approver has to know of the approval: where it will not hold
    /// for the same change in a clone.
    pub fn approval_notes(&self, root: &Path) -> Vec<String> {
        let mut out = self.link_notes();
        out.extend(self.warnings.iter().cloned());
        out.extend(self.unclear.clone());
        out.extend(self.note());
        let mut apart: Vec<&str> = self.paths.iter().map(String::as_str).collect();
        apart.retain(|p| self.apart.contains_key(*p));
        // What a filter makes of a file is never what is committed, and in a
        // fresh clone git does not know yet that nobody edited it.
        let names: Vec<&[u8]> = apart.iter().map(|p| p.as_bytes()).collect();
        let git = crate::git::hardened_git(root);
        let attributes = crate::git::checkout_attributes(git, &[], &names).unwrap_or_default();
        let mut attributes = attributes.iter();
        let (filtered, apart): (Vec<&str>, Vec<&str>) = apart.into_iter().partition(|_| {
            let filter = attributes.next().map(|v| v[5].as_str());
            filter.is_some_and(|f| !["unspecified", "unset", "lfs"].contains(&f))
        });
        if !filtered.is_empty() {
            out.push(format!(
                "{} is written by a filter, which is not run here, and git does not know whether it was edited since: the approval covers just this state. If all is committed, run `sleep 1; git update-index --refresh` and approve again, and run the same before the gate",
                few(&filtered)
            ));
        }
        if !apart.is_empty() {
            out.push(format!(
                "the commit or the index has another content of {} than the work tree: the approval covers just this state and holds for no other, so commit first and approve what is committed",
                few(&apart)
            ));
        }
        let both = self.checkout.files.iter().map(|f| f.path.as_str());
        let mut old: Vec<&str> = both
            .filter(|p| !self.only_checkout.contains(*p) && !self.apart.contains_key(*p))
            .collect();
        if !old.is_empty() {
            let written = crate::git::with_checked_out_bytes(root, &old);
            old.retain(|p| !written.contains(*p));
        }
        if !old.is_empty() {
            out.push(format!(
                "the content of {0} changes, and so does the way it is checked out. The approval binds the bytes that lie here, and those need not be the ones that a clone will have; the gate then refuses it. To be sure, commit the change and approve it in a fresh clone",
                few(&old)
            ));
        }
        out
    }

    /// Which of them are links and where these lead, and which count because
    /// a protected link leads to them.
    fn link_notes(&self) -> Vec<String> {
        let list = |all: Vec<String>, what: &str| {
            (!all.is_empty()).then(|| format!("{}{what}", all.join(", ")))
        };
        // One that is not followed is among the warnings.
        let to = |p: &String| {
            let to = self.links.leads.get(p)?.as_ref()?;
            Some(format!("{p} is a link to {to}"))
        };
        let links = self.paths.iter().filter_map(to).collect();
        let behind = self.behind.iter();
        let behind = behind.map(|(p, name)| format!("{name} leads to {p}"));
        let what = ": what a protected path leads to is protected as well";
        [
            list(links, ": the approval covers what is there now as well"),
            list(behind.collect(), what),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Why files count that the change does not touch.
    pub fn note(&self) -> Option<String> {
        if self.only_checkout.is_empty() {
            return None;
        }
        let mut files: Vec<&str> = self.only_checkout.iter().map(String::as_str).collect();
        files.sort_unstable();
        let inputs: Vec<&str> = self.checkout.inputs.iter().map(String::as_str).collect();
        Some(format!(
            "the content of {} is as it was, but {} decides which bytes a checkout gives it (`git check-attr -a -- PATH` shows the attributes)",
            few(&files),
            few(&inputs),
        ))
    }

    /// What an approval of them binds ([`content_changes_digest`]). For a
    /// file that is checked out in another way this includes how; if its
    /// content is as it was, git's id stands for that: an existing work tree
    /// still has the old bytes, and a fresh clone the new ones.
    ///
    /// The content is that of the work tree. Where the commit or the index
    /// has another one that is not the base's either, it includes that.
    ///
    /// Of a link it includes where that leads and the state of all that is
    /// there: the target alone let its content change after the approval
    /// (1.0.0-rc.9 audit). A Git LFS file is bound by the content its pointer
    /// names, so that it does not matter whether that was fetched. A link or a
    /// submodule that became a directory is gone, and the files in it are
    /// changes of their own.
    pub fn digest(&self, root: &Path) -> Result<String> {
        self.digest_as(root, Form::Now)
    }

    fn digest_as(&self, root: &Path, form: Form) -> Result<String> {
        let states = self.checkout.files.iter();
        let states: std::collections::HashMap<&str, &str> = states
            .map(|f| (f.path.as_str(), f.state.as_str()))
            .collect();
        let checkout = |path: &str| {
            let state = states.get(path)?;
            Some((*state, self.only_checkout.contains(path)))
        };
        let mut paths = self.paths.clone();
        let mut fetched = Default::default();
        let old = form == Form::BeforeLinks;
        match form {
            Form::BeforeLinks => paths.retain(|p| !self.behind.contains_key(p)),
            _ => paths.extend(self.links.changed.iter().cloned()),
        }
        if form == Form::Now && repo_toplevel(root).is_ok() {
            fetched = crate::git::lfs_contents(root, &paths)?;
        }
        let leads = (!old).then_some(&self.links.leads);
        let mut lines = lines_of(root, &paths, &checkout, self, leads, &fetched)?;
        if !old {
            lines.extend(self.links.content.iter().cloned());
        }
        Ok(format!(
            "sha256:{}",
            sha256_hex(lines.join("\n").as_bytes())
        ))
    }
}

/// The forms of what an approval binds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Now,
    /// A file of Git LFS stands for what lies in the work tree, be it the
    /// content or the pointer, as up to 1.0.0-rc.9.
    Pointers,
    /// So it does, and a link for its target alone.
    BeforeLinks,
}

/// The first few of `all`, and how many more there are.
pub(super) fn few(all: &[&str]) -> String {
    let more = match all.len() {
        0..=5 => String::new(),
        n => format!(" and {} more", n - 5),
    };
    format!("{}{more}", all[..all.len().min(5)].join(", "))
}

/// `name` in a line of what an approval binds. A TAB or a line end in it
/// would let one file stand for two (1.0.0-rc.10 review). No other name looks
/// like what is written then: it begins with a control character.
pub(super) fn in_line(name: &str) -> std::borrow::Cow<'_, str> {
    match name.contains(char::is_control) {
        true => format!("\u{1}{}", name.escape_default()).into(),
        false => name.into(),
    }
}

/// `checkout` gives the state of a path that is checked out in another way,
/// and whether that is all that changed; `leads` where a link leads;
/// `fetched` the content of those that Git LFS has.
fn lines_of<'a>(
    root: &Path,
    paths: &[String],
    checkout: &dyn Fn(&str) -> Option<(&'a str, bool)>,
    found: &ProtectedChanges,
    leads: Option<&std::collections::HashMap<String, Option<String>>>,
    fetched: &std::collections::HashMap<String, String>,
) -> Result<Vec<String>> {
    // Paths are hashed exactly as git names them: rewriting `\` to `/`
    // would hash a different (absent) file than the one changed.
    let mut sorted: Vec<String> = paths
        .iter()
        .map(|p| p.trim_start_matches("./").to_string())
        .collect();
    sorted.sort();
    sorted.dedup();
    let mut lines = Vec::with_capacity(sorted.len());
    for p in &sorted {
        // A name that is not valid UTF-8 reaches this point with U+FFFD in
        // place of its bytes. No such file exists, so it would be bound as
        // the constant `deleted` whatever its content (1.0.0-rc.2 audit).
        if p.contains(char::REPLACEMENT_CHARACTER) {
            anyhow::bail!(
                "protected path `{p}` is not valid UTF-8, so an approval cannot be bound to its content; rename the file"
            );
        }
        let rel = Path::new(p);
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            })
        {
            anyhow::bail!("changed path `{p}` is not inside the repository");
        }
        let written = checkout(p);
        if let Some((how, true)) = written {
            lines.push(format!("{}\tcheckout:{how}", in_line(p)));
            continue;
        }
        let full = root.join(rel);
        let state = match std::fs::symlink_metadata(&full) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "deleted".to_string(),
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to inspect {}", full.display()));
            }
            Ok(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&full)
                    .with_context(|| format!("Failed to read link {}", full.display()))?;
                let target = sha256_hex(target.to_string_lossy().as_bytes());
                match leads {
                    None => format!("symlink:sha256:{target}"),
                    Some(leads) => {
                        let to = leads.get(p).with_context(|| {
                            format!("{p} is a link and git does not say what it leads to, so no approval can cover it")
                        })?;
                        let to = in_line(to.as_deref().unwrap_or_default());
                        format!("link:sha256:{target}\tleads:{to}")
                    }
                }
            }
            Ok(m) if m.is_dir() && found.replaced.contains(p) => "deleted".to_string(),
            Ok(m) if m.is_dir() => format!("gitlink:{}", submodule_commit(root, p)?),
            Ok(_) => match fetched.get(p) {
                Some(content) => format!("sha256:{content}"),
                None => {
                    let bytes = std::fs::read(&full)
                        .with_context(|| format!("Failed to read {}", full.display()))?;
                    format!("sha256:{}", sha256_hex(&bytes))
                }
            },
        };
        let mut line = format!("{}\t{state}", in_line(p));
        if let Some((how, _)) = written {
            line.push_str(&format!("\tcheckout:{how}"));
        }
        for other in found.apart.get(p).into_iter().flatten() {
            line.push_str(&format!("\t{other}"));
        }
        lines.push(line);
    }
    Ok(lines)
}

/// The commit that stands for the content of the submodule at `path`: the
/// one checked out, or the one the index records when it is not checked out
/// (`actions/checkout` leaves submodules out by default). A commit says
/// nothing about uncommitted edits, so a submodule that has any is an error,
/// and so is a directory that is no submodule.
fn submodule_commit(root: &Path, path: &str) -> Result<String> {
    let dir = &root.join(path);
    if std::fs::symlink_metadata(dir.join(".git")).is_err() {
        let empty = std::fs::read_dir(dir)
            .with_context(|| format!("Failed to read {}", dir.display()))?
            .next()
            .is_none();
        let recorded = index_gitlink(root, path)?;
        return match recorded {
            Some(commit) if empty => Ok(commit),
            Some(_) => anyhow::bail!(
                "submodule {} is not checked out, yet the directory has files in it; an approval cannot cover them",
                dir.display()
            ),
            None => anyhow::bail!(
                "changed path {} is a directory that is not a submodule; it cannot be bound to content",
                dir.display()
            ),
        };
    }
    let git = |args: &[&str]| {
        crate::git::hardened_git_in_submodule(dir)
            .args(args)
            .output()
    };
    let top = git(&["rev-parse", "--show-toplevel"])
        .context("failed to run git rev-parse --show-toplevel in a submodule")?;
    let top = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim_end_matches(['\n', '\r']));
    let same = |a: &Path, b: &Path| match (a.canonical(), b.canonical()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same(&top, dir) {
        anyhow::bail!(
            "changed path {} is not the work tree of a submodule git can read; it cannot be bound to content",
            dir.display()
        );
    }
    if crate::git::submodule_has_edits(root, dir) {
        anyhow::bail!(
            "submodule {} has uncommitted changes, which an approval cannot cover; commit or remove them",
            dir.display()
        );
    }
    let o = git(&["rev-parse", "--verify", "HEAD"])
        .context("failed to run git rev-parse HEAD in a submodule")?;
    if !o.status.success() {
        anyhow::bail!("submodule {} has no checked-out commit", dir.display());
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Those of `paths` that are plain directories now and were something else at
/// the commit `base`. Of a directory that was one before, a list that names
/// it says nothing of the files in it. Nor are they protected by a pattern for
/// names that end as this one (`**/a`): nobody would see a later change.
fn replaced_by_directories(
    root: &Path,
    base: &str,
    paths: &[String],
    set: &ProtectedSet,
) -> Result<std::collections::HashSet<String>> {
    let is_dir = |p: &&String| {
        let full = root.join(p);
        std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_dir())
            && !is_there(&full)
            && (!set.covers(p, false) || set.covers(&format!("{p}/\u{2}"), false))
    };
    let mut out = std::collections::HashSet::new();
    let base = crate::git::resolve_base(root, base)?;
    for path in paths.iter().filter(is_dir) {
        let was = crate::git::hardened_git(root)
            .args(["--literal-pathspecs", "ls-tree", "--full-tree", "-z", &base])
            .args(["--", path])
            .output()
            .context("failed to run git ls-tree")?;
        // `<mode> <type> <object>` TAB `<path>` NUL
        let was = String::from_utf8_lossy(&was.stdout).into_owned();
        let was = was.split(' ').nth(1);
        if was.is_some_and(|t| t != "tree") && index_gitlink(root, path)?.is_none() {
            out.insert(path.clone());
        }
    }
    Ok(out)
}

/// The commit the index of the repository at `root` records for the
/// submodule at `path`, if it is one.
fn index_gitlink(root: &Path, path: &str) -> Result<Option<String>> {
    let o = crate::git::hardened_git(root)
        .args([
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ])
        .output()
        .context("failed to run git ls-files --stage")?;
    if !o.status.success() {
        anyhow::bail!(
            "git ls-files --stage failed: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    let out = String::from_utf8_lossy(&o.stdout);
    Ok(out.split('\0').find_map(|e| {
        let (meta, name) = e.split_once('\t')?;
        let mut meta = meta.split(' ');
        (name == path && meta.next() == Some("160000"))
            .then(|| meta.next().map(String::from))
            .flatten()
    }))
}

/// The top level of the git work tree containing `dir`.
pub fn repo_toplevel(dir: &Path) -> Result<PathBuf> {
    let o = crate::git::hardened_git(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .context("failed to run git rev-parse --show-toplevel")?;
    if !o.status.success() {
        anyhow::bail!(
            "{} is not inside a git work tree: {}",
            dir.display(),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(PathBuf::from(
        String::from_utf8_lossy(&o.stdout).trim_end_matches(['\n', '\r']),
    ))
}

/// The parents of `commit` when it is a merge, and none otherwise. Read from
/// the commit itself: in a shallow clone `git log` knows of none.
pub fn merge_parents(repo: &Path, commit: &str) -> Result<Vec<String>> {
    let o = crate::git::hardened_git(repo)
        .args(["cat-file", "commit", commit])
        .output()
        .context("Failed to run git")?;
    if !o.status.success() {
        anyhow::bail!("git cannot read commit {commit} in {}", repo.display());
    }
    let text = String::from_utf8_lossy(&o.stdout);
    let header = text.lines().take_while(|l| !l.is_empty());
    let parents: Vec<String> = header
        .filter_map(|l| l.strip_prefix("parent "))
        .map(str::to_string)
        .collect();
    Ok(if parents.len() > 1 { parents } else { vec![] })
}

/// The commit that is checked out in `repo`, if there is one, and its parents
/// when it is a merge: what a decision about its changes says it judged.
pub fn judged_commit(repo: &Path) -> Result<(Option<String>, Vec<String>)> {
    let Ok(head) = crate::git::resolve_commit(repo, "HEAD") else {
        return Ok((None, vec![]));
    };
    let parents = merge_parents(repo, &head)?;
    Ok((Some(head), parents))
}

#[derive(Debug, Clone, Default)]
pub struct GateOptions {
    pub expected_policy_digest: Option<String>,
    /// Repository-relative paths the change modifies, when known.
    pub changed_paths: Option<Vec<String>>,
    /// Where `changed_paths` came from: `diff:<base>` when the gate computed
    /// them from git, `list` when a caller supplied them (the default).
    pub changed_paths_from: Option<String>,
    /// The commit that `<base>` named.
    pub changed_paths_base: Option<String>,
    /// With a list of changed paths, the commit that the change is compared
    /// with, if the caller knows it: what decides how protected files are
    /// checked out is then compared as well. Without it, a change of an
    /// attributes file counts for every protected file below it.
    pub checkout_base: Option<String>,
    /// The commit that is checked out, when `changed_paths` is set
    /// ([`judged_commit`]).
    pub changed_paths_head: Option<String>,
    /// The parents of `changed_paths_head` when it is a merge, else none.
    pub changed_paths_parents: Vec<String>,
    /// Those of `changed_paths` that are, or were, submodules
    /// ([`changed_submodules_since`]). A directory at a changed path is
    /// taken for one in any case.
    pub changed_submodules: Vec<String>,
    /// Repository-relative path of the policy file, so editing it counts as
    /// a protected change.
    pub policy_repo_path: Option<String>,
    pub approval: Option<Approval>,
    pub approver_key: Option<PathBuf>,
    /// Work-tree root the changed paths are relative to; v2 approvals are
    /// checked against the content found here.
    pub repo_root: Option<PathBuf>,
    /// Integrity of each evidence report, in the order of the reports.
    pub evidence: Vec<EvidenceIntegrity>,
    /// For each report, in order, why it is not shown to be about the gated
    /// commit ([`bind_evidence`]); `None` when it is, or claims no commit.
    /// A strict decision leaves such a report unresolved, any other warns.
    /// One entry per report is needed.
    pub unbound: Vec<Option<String>>,
    /// Decide strictly even if the policy does not ask for it. The pipeline
    /// sets this: a policy that is not pinned could drop its own `strict`.
    pub strict: bool,
}

impl GateOptions {
    fn strict_under(&self, policy: &LoadedPolicy) -> bool {
        self.strict || policy.policy.policy.strict
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Protection {
    pub outcome: RuleOutcome,
    pub policy_digest_pinned: bool,
    pub changed_paths_checked: bool,
    /// The decision was strict: asked for by the policy or by the pipeline
    /// (`gate --strict`). Absent when it was not (schema 1.1.0).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict: bool,
    /// `diff:<base>` or `list` (v0.23; absent in older records).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_paths_from: Option<String>,
    /// The commit that `<base>` named then (schema 1.2.0; absent for a
    /// list and in older records).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_paths_base: Option<String>,
    /// The commit that was checked out then, whose changes since the base
    /// were looked at (schema 1.2.0; absent as the base is).
    // Since 1.0.0-rc.10 with a list as well, and then without a base. The
    // text above is part of the frozen schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_paths_head: Option<String>,
    /// The parents of that commit when it is a merge (schema 1.2.0). In a
    /// pull request GitHub checks out a merge of its own, which no later
    /// clone has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_paths_parents: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected_changes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// Key id of the verified approval signature (absent in decisions made
    /// before v0.13, and when no approval was needed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PolicyRef {
    pub name: String,
    pub version: String,
    pub digest: String,
    pub path: String,
    /// Organisation and team layers the policy was merged under (v0.32),
    /// outermost first; `digest` is the repository layer's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<super::policy_layers::LayerRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DecisionSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature_hex: String,
}

/// The record of one gate decision. `decision_digest` covers every other
/// field except `signature`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Decision {
    /// Refused on read when it names a schema this release does not read.
    #[serde(deserialize_with = "crate::schemas::de_decision_version")]
    #[schemars(with = "String")]
    pub schema_version: String,
    pub tool_version: String,
    pub decided_at: Timestamp,
    pub outcome: Outcome,
    pub policy: PolicyRef,
    pub subjects: Vec<Subject>,
    pub sources: Vec<SourceRef>,
    /// Integrity of each evidence report (v0.23; absent in older records).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceIntegrity>,
    pub protection: Protection,
    pub rules: Vec<RuleResult>,
    pub reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// OpenTelemetry trace id of the run that made the decision, when
    /// tracing was on (v0.34; covered by the digest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
    pub decision_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<DecisionSignature>,
}

impl Decision {
    pub fn compute_digest(&self) -> Result<String> {
        let mut copy = self.clone();
        copy.decision_digest = String::new();
        copy.signature = None;
        Ok(format!(
            "sha256:{}",
            sha256_hex(serde_json::to_string(&copy)?.as_bytes())
        ))
    }

    pub fn seal(&mut self) -> Result<()> {
        self.decision_digest = self.compute_digest()?;
        Ok(())
    }

    pub fn sign(&mut self, key: &Path) -> Result<()> {
        self.signature = None;
        self.seal()?;
        let (key_id, sig) =
            crate::artifact::sign_message_ed25519(self.decision_digest.as_bytes(), key)?;
        self.signature = Some(DecisionSignature {
            algorithm: "ed25519".into(),
            key_id,
            signature_hex: sig,
        });
        Ok(())
    }

    /// True when the digest matches the content, a signature is of the kind
    /// this release makes and, if a key is given, verifies against it.
    pub fn verify(&self, key: Option<&Path>) -> Result<bool> {
        if self.compute_digest()? != self.decision_digest {
            return Ok(false);
        }
        // Nothing covers the label, and there is one kind of signature: under
        // another name this is not the record that was signed (1.0.0-rc.6
        // audit).
        if let Some(sig) = &self.signature
            && sig.algorithm != "ed25519"
        {
            return Ok(false);
        }
        match (key, &self.signature) {
            (None, _) => Ok(true),
            (Some(_), None) => Ok(false),
            (Some(k), Some(sig)) => crate::artifact::verify_message_ed25519(
                self.decision_digest.as_bytes(),
                &sig.key_id,
                &sig.signature_hex,
                k,
            ),
        }
    }
}

/// With what was not looked at.
fn check_protection(
    policy: &LoadedPolicy,
    opts: &GateOptions,
) -> Result<(Protection, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut p = Protection {
        outcome: RuleOutcome::Satisfied,
        policy_digest_pinned: opts.expected_policy_digest.is_some(),
        changed_paths_checked: opts.changed_paths.is_some(),
        strict: opts.strict_under(policy),
        changed_paths_from: opts.changed_paths.as_ref().map(|_| {
            opts.changed_paths_from
                .clone()
                .unwrap_or_else(|| "list".to_string())
        }),
        changed_paths_base: opts.changed_paths_base.clone(),
        changed_paths_head: opts.changed_paths_head.clone(),
        changed_paths_parents: opts.changed_paths_parents.clone(),
        protected_changes: vec![],
        approved_by: None,
        approver_key_id: None,
        reasons: vec![],
    };
    if p.strict {
        for (done, why) in [
            (
                p.policy_digest_pinned,
                "strict acceptance requires a pinned policy digest (--policy-digest)",
            ),
            (
                p.changed_paths_checked,
                "strict acceptance requires the changed paths (--diff or --changed-files)",
            ),
            (
                opts.changed_paths_from.is_some()
                    || opts.changed_paths.as_ref().is_none_or(|c| !c.is_empty()),
                "strict acceptance does not accept an empty list of changed paths: a command that failed writes one too (use --diff)",
            ),
        ] {
            if !done {
                p.outcome = RuleOutcome::Violated;
                p.reasons.push(why.into());
            }
        }
    }
    if let Some(expected) = &opts.expected_policy_digest {
        let expected = if expected.starts_with("sha256:") {
            expected.clone()
        } else {
            format!("sha256:{expected}")
        };
        if expected != policy.digest {
            p.outcome = RuleOutcome::Violated;
            p.reasons.push(format!(
                "policy digest {} does not match the pinned {expected}",
                policy.digest
            ));
        }
    }
    if let Some(changed) = &opts.changed_paths {
        let found = ProtectedChanges::find(
            &policy.policy.protect.paths,
            opts.policy_repo_path.as_deref(),
            opts.repo_root.as_deref(),
            changed,
            &opts.changed_submodules,
            opts.changed_paths_base
                .as_deref()
                .or(opts.checkout_base.as_deref()),
        )?;
        if !found.paths.is_empty() {
            p.protected_changes = found.paths.clone();
            match approval_status(policy, opts, &found)? {
                Ok((by, key_id)) => {
                    p.approved_by = Some(by);
                    p.approver_key_id = Some(key_id);
                }
                Err(why) => {
                    p.outcome = RuleOutcome::Violated;
                    p.reasons.push(format!(
                        "the change modifies protected paths ({}) and {why}",
                        found.paths.join(", ")
                    ));
                    if !found.behind.is_empty() {
                        let behind = found.behind.iter();
                        let behind: Vec<String> = behind
                            .map(|(path, name)| format!("{name} leads to {path}"))
                            .collect();
                        let behind: Vec<&str> = behind.iter().map(String::as_str).collect();
                        p.reasons.push(format!(
                            "what a protected path leads to is protected as well: {}",
                            few(&behind)
                        ));
                    }
                    p.reasons.extend(found.unclear.clone());
                    if let Some(note) = found.note() {
                        p.reasons.push(if found.checkout.compared {
                            format!("{note}; take that edit back, or have it approved")
                        } else if opts.checkout_base.is_some() {
                            format!("{note}; the list of changed files names one that is at the given base as it is now, so the list was not made against that base: give the commit it was made against")
                        } else {
                            format!("{note}; a list of changed files does not say whether it does so in another way than before: --diff compares the two")
                        });
                    }
                }
            }
        }
        warnings = found.warnings;
        if let Some(why) = found.unread {
            let root = opts.repo_root.as_deref();
            let own = opts.policy_repo_path.as_deref();
            let there = |root| has_checkout(root, &policy.policy.protect.paths, changed, own);
            if p.strict && root.is_some_and(there) {
                p.reasons.push(format!("strict acceptance: {why}. Run the gate where git can open the checkout (install git, name the checkout in `safe.directory`, keep its .git)"));
                if p.outcome == RuleOutcome::Satisfied {
                    p.outcome = RuleOutcome::Unresolved;
                }
            } else {
                warnings.push(why);
            }
        }
    }
    Ok((p, warnings))
}

/// Whether the files of the repository are at `root`, although git does not
/// open it. A pipeline can also hand over a list of changed files alone, and
/// the policy file, at `own`, with it.
fn has_checkout(root: &Path, protect: &[String], changed: &[String], own: Option<&str>) -> bool {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let own = own.map(|own| root.join(own));
    let below = |path: &Path| {
        let mut walk = ignore::WalkBuilder::new(path);
        walk.standard_filters(false).build().flatten()
    };
    // A file, or a directory that has one in it. A link is one, wherever it
    // leads.
    let is_file = |path: &Path| {
        std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()) && Some(path) != own.as_deref()
    };
    let there = |path: &Path| is_file(path) || below(path).any(|e| is_file(e.path()));
    // `golden` for `golden/**` and `golden/v*`, and a path without a pattern.
    let starts = protect.iter().map(|p| literal_start(p));
    let mut starts = starts.flat_map(|s| [s[..s.rfind('/').unwrap_or(0)].to_string(), s]);
    root.ancestors()
        .any(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
        || changed.iter().any(|c| there(&root.join(c)))
        // A pattern without a beginning can protect a link anywhere.
        || starts.any(|start| match &start[..] {
            "" => below(&root).any(|e| e.path_is_symlink()),
            start => there(&root.join(start)),
        })
}

/// The changed paths that `[protect] paths` or the policy file itself
/// protects, as the change names them.
///
/// Git reports a submodule as one changed path that stands for everything
/// below it, so one is protected when some path inside it could match a
/// pattern: `golden/**` protects the submodule `golden`, and `*.lock` (which
/// matches at any depth) protects every submodule. `submodules` names the
/// changed paths that are or were submodules, so that one the change
/// removed or replaced by a link is still seen as such.
///
/// A path that differs from a protected one only in the case of its letters,
/// or in whether accents are part of them, is protected too: Windows and
/// macOS read `Golden/x` as `golden/x` (1.0.0-rc.5 audit). So is one that
/// differs in what they leave out of a name: `golden./x`, or a code point
/// that is not seen.
pub fn protected_hits(
    protect: &[String],
    policy_repo_path: Option<&str>,
    repo_root: Option<&Path>,
    changed: &[String],
    submodules: &[String],
) -> Result<Vec<String>> {
    let set = ProtectedSet::new(protect, policy_repo_path)?;
    let submodules: std::collections::HashSet<&str> = submodules
        .iter()
        .map(|s| s.trim_start_matches("./"))
        .collect();
    let mut hits = Vec::new();
    for c in changed {
        let c = c.trim_start_matches("./").to_string();
        let slash = normalise(&c);
        let whole_tree = submodules.contains(c.as_str())
            || repo_root
                .is_some_and(|r| std::fs::symlink_metadata(r.join(&c)).is_ok_and(|m| m.is_dir()));
        let hit = |name: &str| {
            let above = Folded::new(&format!("{name}/"));
            set.names(&Folded::new(name))
                // The protected files lie below `c`, whatever `c` is.
                || set.starts_below(&above)
                || (whole_tree && set.reaches_below(name))
        };
        let seen = super::checkout::as_seen(&slash, false);
        if hit(&slash)
            || (seen != slash.as_str() && hit(&seen))
            || (c != slash && !set.globs.matches(&Folded::new(&c)).is_empty())
        {
            hits.push(c);
        }
    }
    Ok(hits)
}

/// What `[protect] paths` and the policy's own path stand for.
pub(super) struct ProtectedSet {
    /// The policy's path is one of them.
    globs: FoldedSet,
    /// What every match of a pattern starts with, and the policy's path.
    prefixes: Vec<Folded>,
    patterns: Vec<String>,
}

impl ProtectedSet {
    pub(super) fn new(protect: &[String], policy_repo_path: Option<&str>) -> Result<Self> {
        let mut patterns = Vec::new();
        for pat in protect {
            patterns.extend(super::policy::protect_readings(pat)?);
        }
        patterns.extend(policy_repo_path.map(|p| globset::escape(&normalise(p))));
        Self::of(patterns)
    }

    fn of(patterns: Vec<String>) -> Result<Self> {
        let starts = patterns.iter().map(|p| Folded::new(&literal_start(p)));
        Ok(Self {
            prefixes: starts.collect(),
            globs: FoldedSet::new(&patterns).context("invalid [protect] globs")?,
            patterns,
        })
    }

    /// Each pattern by itself.
    pub(super) fn each(&self) -> Result<Vec<(&str, Self)>> {
        let alone = |p: &'_ String| Self::of(vec![p.clone()]);
        let each = self.patterns.iter().map(|p| Ok((p.as_str(), alone(p)?)));
        each.collect()
    }

    fn names(&self, name: &Folded) -> bool {
        !self.globs.matches(name).is_empty()
    }

    /// Whether protected files lie below the directory `above`, by the text
    /// that their pattern starts with.
    fn starts_below(&self, above: &Folded) -> bool {
        self.prefixes.iter().any(|p| p.starts_with(above))
    }

    /// Whether a file that git tracks, or a submodule, is protected.
    pub(super) fn covers(&self, path: &str, submodule: bool) -> bool {
        self.covers_name(&Name::new(path)) || (submodule && self.reaches_below(path))
    }

    pub(super) fn covers_name(&self, name: &Name) -> bool {
        name.0.iter().any(|name| self.names(name))
    }

    /// Whether there can be a protected file below the directory `dir`; it is
    /// empty for the top of the repository.
    fn reaches_below(&self, dir: &str) -> bool {
        let above = match dir {
            "" => Name(vec![Folded::new("")]),
            dir => Name::above(dir),
        };
        // It counts as protected when that cannot be worked out.
        self.ahead(&above).is_none_or(|a| a.is_some())
    }

    /// What can still make a name that starts with `above` a protected one, as
    /// it is and as the systems see it, if anything can. After two for which it
    /// is equal the same names are protected. `None` if that cannot be worked
    /// out.
    pub(super) fn ahead(&self, above: &Name) -> Option<Option<[Option<Ahead>; 2]>> {
        let plain = self.globs.ahead(&above.0[0])?;
        let seen = match above.0.get(1) {
            Some(seen) => self.globs.ahead(seen)?,
            None => plain.clone(),
        };
        let any = plain.is_some() || seen.is_some();
        Some(any.then_some([plain, seen]))
    }

    /// Whether the directory `above` has a part in what is protected below it
    /// by its name.
    pub(super) fn told_apart(&self, above: &Name) -> bool {
        above.0.iter().any(|above| self.globs.told_apart(above))
    }
}

/// A name as it is and, if that is another, as the systems see it.
pub(super) struct Name(Vec<Folded>);

impl Name {
    pub(super) fn new(path: &str) -> Self {
        let name = normalise(path);
        let seen = super::checkout::as_seen(&name, false);
        let seen = (seen != name.as_str()).then(|| Folded::new(&seen));
        Self([Folded::new(&name)].into_iter().chain(seen).collect())
    }

    /// What all names below the directory `dir` start with.
    pub(super) fn above(dir: &str) -> Self {
        Self::new(&format!("{}/", normalise(dir)))
    }
}

/// The text that every match of a pattern starts with.
fn literal_start(pattern: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        // `[[]` is how a pattern spells `[`.
        let mut class = rest.strip_prefix('[').unwrap_or_default().chars();
        let (c, long) = match (c, class.next(), class.next()) {
            ('[', Some(only), Some(']')) if !matches!(only, '!' | '^') => {
                (only, 2 + only.len_utf8())
            }
            ('*' | '?' | '[' | '{' | '\\', ..) => break,
            _ => (c, c.len_utf8()),
        };
        out.push(c);
        rest = &rest[long..];
    }
    out
}

/// A warning that names the paths of `[protect]` that match nothing.
pub fn protects_nothing_note(
    protect: &super::policy::Protect,
    root: &Path,
    changed: &[String],
) -> Option<String> {
    let unused = protects_nothing(protect, root, changed);
    let more = match unused.len() {
        0 => return None,
        n if n > 5 => format!(" and {} more", n - 5),
        _ => String::new(),
    };
    let first: Vec<String> = unused.iter().take(5).map(|p| format!("`{p}`")).collect();
    Some(format!(
        "[protect] path {}{more} matches no file of the repository and none that the change touches: check how it is written",
        first.join(", ")
    ))
}

/// The paths of `[protect]`, as the policy states them, that name no file of
/// the repository at `root`, nor one that the change touches: spelled wrong,
/// perhaps. Nothing when git does not list the files.
///
/// A path that can be read in several ways is looked for in all of them, and
/// only one of them has to be there.
fn protects_nothing<'a>(
    protect: &'a super::policy::Protect,
    root: &Path,
    changed: &[String],
) -> Vec<&'a str> {
    let crate::git::Tracked::Files(files) = crate::git::tracked_files(root) else {
        return Vec::new();
    };
    let (mut patterns, mut of) = (Vec::new(), Vec::new());
    let mut found = Vec::new();
    let is_link = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
    for (at, (_, forms)) in protect.stated.iter().enumerate() {
        // Ignored, or a submodule that is not checked out, or, for a pattern,
        // in a linked directory, whose files git has under another name.
        found.push(forms.iter().any(|f| {
            let name = f.strip_suffix("/**").unwrap_or(f);
            let start = literal_start(f);
            let dirs = start
                .match_indices('/')
                .map(|(at, _)| root.join(&start[..at]));
            std::fs::symlink_metadata(root.join(name)).is_ok()
                || dirs.into_iter().any(|dir| is_link(&dir))
        }));
        for form in forms {
            for reading in super::policy::protect_readings(form).unwrap_or_default() {
                patterns.push(reading);
                of.push(at);
            }
        }
    }
    let Ok(set) = FoldedSet::new(&patterns) else {
        return Vec::new();
    };
    let names = files.iter().map(|f| f.to_string_lossy());
    for name in names.chain(changed.iter().map(|c| c.as_str().into())) {
        for i in set.matches(&Folded::new(&normalise(&name))) {
            found[of[i]] = true;
        }
    }
    if found.contains(&false)
        && let Ok(protected) = ProtectedSet::new(&patterns, None)
        && let Ok(links) = Links::find(root, None, changed, &protected)
    {
        for i in links
            .names
            .iter()
            .flat_map(|n| set.matches(&Folded::new(n)))
        {
            found[of[i]] = true;
        }
    }
    let stated = protect.stated.iter().zip(found);
    stated
        .filter(|(_, found)| !found)
        .map(|((raw, _), _)| raw.trim())
        .collect()
}

fn approval_status(
    policy: &LoadedPolicy,
    opts: &GateOptions,
    found: &ProtectedChanges,
) -> Result<std::result::Result<(String, String), String>> {
    let Some(a) = &opts.approval else {
        return Ok(Err("no approval was supplied".into()));
    };
    let Some(key) = &opts.approver_key else {
        return Ok(Err(
            "no approver public key was supplied to check the approval".into(),
        ));
    };
    if a.policy_digest != policy.digest {
        return Ok(Err("the approval is for a different policy".into()));
    }
    let want = match a.version {
        1 => {
            if opts.strict_under(policy) {
                return Ok(Err("the approval is v1, which binds path names but not content, approver or expiry; strict acceptance requires a v2 approval".into()));
            }
            if !policy.policy.protect.accept_v1_approvals {
                return Ok(Err("the approval is v1, which binds path names but not content, approver or expiry; re-approve with this version (or set [protect] accept_v1_approvals = true)".into()));
            }
            changes_digest(&found.paths)
        }
        2 => {
            let Some(exp) = &a.expires_at else {
                return Ok(Err("the v2 approval has no expiry".into()));
            };
            if Timestamp::now() >= *exp {
                return Ok(Err(format!("the approval expired at {exp}")));
            }
            let Some(root) = &opts.repo_root else {
                return Ok(Err(
                    "no repository root was supplied to bind the approval to file content".into(),
                ));
            };
            found.digest(root)?
        }
        v => return Ok(Err(format!("approval format version {v} is not supported"))),
    };
    // One of a file of Git LFS that was made up to 1.0.0-rc.9.
    let same = a.changes_digest == want
        || (a.version == 2
            && opts.repo_root.as_deref().is_some_and(|root| {
                found
                    .digest_as(root, Form::Pointers)
                    .is_ok_and(|d| a.changes_digest == d)
            }));
    if !same {
        let old = |root: &Path| found.digest_as(root, Form::BeforeLinks);
        if a.version == 2
            && opts
                .repo_root
                .as_deref()
                .and_then(|root| old(root).ok())
                .is_some_and(|d| a.changes_digest == d)
        {
            return Ok(Err(
                "the approval was made by a version before 1.0.0-rc.10, which bound where a link points and not what it leads to: look at that too, and approve the change again".into(),
            ));
        }
        return Ok(Err(
            "the approval does not cover exactly these protected changes".into(),
        ));
    }
    let msg = match a.signed_message() {
        Ok(m) => m,
        Err(why) => return Ok(Err(why)),
    };
    if !crate::artifact::verify_message_ed25519(msg.as_bytes(), &a.key_id, &a.signature_hex, key)? {
        return Ok(Err("the approval signature does not verify".into()));
    }
    Ok(Ok((a.approved_by.clone(), a.key_id.clone())))
}

fn normalise(p: &str) -> String {
    p.trim_start_matches("./").replace('\\', "/")
}

/// Evaluates the policy and protection and returns a sealed decision.
pub fn decide(
    policy: &LoadedPolicy,
    reports: &[AcceptanceReport],
    opts: &GateOptions,
) -> Result<Decision> {
    let mut span = crate::telemetry::span("gate.decide");
    let d = decide_inner(policy, reports, opts);
    match &d {
        Ok(d) => span.attr("codeproof.outcome", d.outcome.label()),
        Err(e) => span.error(&format!("{e:#}")),
    }
    d
}

/// What to say if a rule asks for `dataset.*` and a result was measured on a
/// data set that no such report is about: a clean bill for one file counted
/// for a model scored on another (1.0.0-rc.13 audit). And whether that is so
/// of every data set measured on. Where it is of some, the policy may mean the
/// others.
fn unmatched_data_sets(policy: &Policy, reports: &[AcceptanceReport]) -> (Option<String>, bool) {
    let (about, results): (Vec<_>, Vec<_>) = reports
        .iter()
        .partition(|r| r.subject.kind == SubjectKind::Dataset);
    let asks = |r: &&AcceptanceReport| super::policy::asks_for(policy, r, "dataset.");
    let about: Vec<&AcceptanceReport> = about.into_iter().filter(asks).collect();
    if about.is_empty() {
        return (None, false);
    }
    let of = |r: &AcceptanceReport| {
        let sets = r.sources.iter().filter(|s| s.kind == "dataset");
        sets.map(|s| (s.digest.clone(), s.path.clone()))
            .collect::<Vec<_>>()
    };
    let known = about.iter().flat_map(|r| of(r)).map(|(d, _)| d);
    let known: BTreeSet<String> = known
        .chain(about.iter().filter_map(|r| r.subject.digest.clone()))
        .collect();
    let results = results
        .iter()
        .filter(|r| super::policy::asks_for(policy, r, ""));
    let used: BTreeMap<String, String> = results.flat_map(|r| of(r)).collect();
    let other = used.iter().filter(|(digest, _)| !known.contains(*digest));
    let other: Vec<&str> = other.map(|(_, path)| path.as_str()).collect();
    let said = (!other.is_empty()).then(|| {
        format!(
            "no data set report is about {}, on which a result was measured, or not about its present content: run `codeproof eval dataset` on the file that was measured on",
            few(&other)
        )
    });
    (said, !other.is_empty() && other.len() == used.len())
}

fn decide_inner(
    policy: &LoadedPolicy,
    reports: &[AcceptanceReport],
    opts: &GateOptions,
) -> Result<Decision> {
    let (protection, not_looked_at) = check_protection(policy, opts)?;
    let rules = evaluate(&policy.policy, reports);

    let strict = protection.strict;
    let mut reasons = Vec::new();
    let mut warnings = Vec::new();
    if reports.is_empty() {
        reasons.push("no evidence reports were supplied".into());
    }
    if !protection.policy_digest_pinned && !strict {
        warnings.push(
            "policy digest was not pinned (--policy-digest): the policy file is trusted as found"
                .into(),
        );
    }
    if !protection.changed_paths_checked && !strict {
        warnings.push(
            "changed paths were not supplied (--diff or --changed-files): protected-path edits were not checked"
                .into(),
        );
    }
    reasons.extend(protection.reasons.iter().cloned());
    warnings.extend(not_looked_at);

    // Evidence integrity. Broken seals already demoted their checks; here
    // the policy can demand that every report be signed by the evidence key.
    let mut evidence_violated = false;
    let unsigned: Vec<&EvidenceIntegrity> = opts
        .evidence
        .iter()
        .filter(|e| e.integrity != Integrity::Signed)
        .collect();
    if policy.policy.policy.require_signed_evidence || strict {
        let who = if policy.policy.policy.require_signed_evidence {
            "the policy"
        } else {
            "strict acceptance"
        };
        if opts.evidence.len() != reports.len() {
            evidence_violated = true;
            reasons.push(format!(
                "{who} requires signed evidence but the integrity of {} of {} report(s) was not established",
                reports.len().saturating_sub(opts.evidence.len()),
                reports.len()
            ));
        }
        for e in &unsigned {
            evidence_violated = true;
            reasons.push(format!(
                "{who} requires signed evidence but {} is {}{}",
                e.path,
                e.integrity.label(),
                e.note
                    .as_deref()
                    .map(|n| format!(": {n}"))
                    .unwrap_or_default()
            ));
        }
    } else {
        for e in &opts.evidence {
            match e.integrity {
                Integrity::Unverified => warnings.push(format!(
                    "{} is unverified: {}",
                    e.path,
                    e.note.as_deref().unwrap_or("it carries no seal")
                )),
                Integrity::Broken => warnings.push(format!(
                    "{} is broken ({}); its checks were demoted",
                    e.path,
                    e.note
                        .as_deref()
                        .unwrap_or("its seal does not match its content")
                )),
                _ => {}
            }
        }
    }
    let mut any_unbound = false;
    if strict {
        if opts.unbound.len() != reports.len() {
            any_unbound = true;
            reasons.push(
                "strict acceptance: it was not established which commit each report is about"
                    .into(),
            );
        }
        for why in opts.unbound.iter().flatten() {
            any_unbound = true;
            reasons.push(format!("strict acceptance: {why}"));
        }
    } else {
        // It may be about something else, and counts. Whoever reads the
        // decision has to know.
        let unbound = opts.unbound.iter().flatten();
        warnings
            .extend(unbound.map(|why| format!("not shown to be about the gated commit: {why}")));
    }
    // A high enough bound is met by any figure if the interval is narrow
    // enough, and its level is in the evidence, not in the policy.
    let low = super::policy::confidence_levels(&policy.policy, reports).low;
    let any_low = strict && !low.is_empty();
    if strict {
        reasons.extend(low.iter().map(|why| format!("strict acceptance: {why}")));
    } else {
        warnings.extend(low);
    }
    // A requirement that nobody saw a test of is met by an exit code alone.
    let mut any_unseen = false;
    if strict {
        let unseen = super::policy::unseen_requirements(&policy.policy, reports);
        any_unseen = !unseen.relied_on.is_empty();
        let relied_on = unseen.relied_on.iter();
        reasons.extend(relied_on.map(|why| format!("strict acceptance: {why}")));
        warnings.extend(unseen.not_asked);
    }
    // The report about another data set says nothing of the one measured on.
    let (unmatched, no_match) = unmatched_data_sets(&policy.policy, reports);
    let any_unmatched = strict && no_match;
    if any_unmatched {
        reasons.extend(unmatched.map(|why| format!("strict acceptance: {why}")));
    } else {
        warnings.extend(unmatched);
    }
    let mut any_not_run = false;
    for (relied_on, why) in super::policy::without_a_run(&policy.policy, reports) {
        if strict && relied_on {
            any_not_run = true;
            reasons.push(format!("strict acceptance: {why}"));
        } else {
            warnings.push(why);
        }
    }
    // What is run, and what counts, is the choice of that file.
    if strict {
        let is_config = |p: &&String| {
            let name = p.rsplit('/').next().unwrap_or(p);
            name.eq_ignore_ascii_case("codeproof.toml") && !protection.protected_changes.contains(p)
        };
        let changed = opts.changed_paths.iter().flatten().filter(is_config);
        let changed: Vec<&str> = changed.map(String::as_str).collect();
        if !changed.is_empty() {
            warnings.push(format!(
                "the change edits {}, which says which tests run and what they have to show, and no path of `[protect]` covers it: add `**/codeproof.toml` to `[protect] paths`, so that such a change needs an approval",
                few(&changed)
            ));
        }
        // And what a runner loads by itself can report what it likes.
        let open = opts.changed_paths.iter().flatten();
        let open = open.map(|p| p.trim_start_matches("./"));
        let open = open.filter(|p| !protection.protected_changes.iter().any(|c| c == p));
        let open = super::runner_files::among(&open.collect::<Vec<_>>());
        if !open.is_empty() {
            warnings.push(format!(
                "the change touches {}, which a test runner or a build tool loads by itself and which can change what the tests report, and no path of `[protect]` covers it: review it, and add what your runner loads to `[protect] paths` (docs/EVIDENCE_INTEGRITY.md, \"What to protect\")",
                few(&open)
            ));
        }
    }
    // Nor may what a strict gate refuses pass through a remediation, where the
    // policy asks for one.
    let mut any_lax = false;
    if strict {
        let lax = reports
            .iter()
            .filter_map(|r| Some((r, super::remediation::not_strict(r)?)));
        for (r, why) in lax {
            if super::policy::asks_for(&policy.policy, r, "remediation.") {
                any_lax = true;
                reasons.push(format!("strict acceptance: {why}"));
            } else {
                warnings.push(format!("no rule asks for `remediation.*`, and {why}"));
            }
        }
    }
    for r in &rules {
        if r.outcome != RuleOutcome::Satisfied {
            for why in &r.reasons {
                reasons.push(format!("[{}] {why}", r.rule));
            }
        }
    }

    let any_violated = protection.outcome == RuleOutcome::Violated
        || evidence_violated
        || rules.iter().any(|r| r.outcome == RuleOutcome::Violated);
    let any_unresolved = reports.is_empty()
        || protection.outcome == RuleOutcome::Unresolved
        || any_unbound
        || any_low
        || any_unseen
        || any_unmatched
        || any_not_run
        || any_lax
        || rules.iter().any(|r| r.outcome == RuleOutcome::Unresolved);
    let outcome = if any_violated {
        Outcome::Block
    } else if any_unresolved {
        match policy.policy.policy.on_inconclusive {
            OnInconclusive::Escalate => Outcome::Escalate,
            OnInconclusive::Block => Outcome::Block,
        }
    } else {
        Outcome::Accept
    };

    // What the evidence does not show, whatever the rules make of it.
    let checks = reports.iter().flat_map(|r| &r.checks);
    let limitations = checks.flat_map(|c| {
        let copies = c.id == "dataset.integrity"
            && (c.measurements.get("duplicate_items")).is_some_and(|n| *n > 0.0);
        let reasons = c.reasons.iter();
        let texts = reasons.filter_map(move |r| {
            // Reports from before 1.0.0-rc.13 do not mark this one.
            let copies = copies && r.contains("item(s) repeat");
            r.strip_prefix(crate::limitations::MARK)
                .or(copies.then_some(r.as_str()))
        });
        texts.map(|text| (c.id.as_str(), text))
    });
    warnings.extend(crate::limitations::by_text(limitations));

    let mut d = Decision {
        schema_version: DECISION_SCHEMA_VERSION.into(),
        tool_version: env!("CARGO_PKG_VERSION").into(),
        decided_at: Timestamp::now(),
        outcome,
        policy: PolicyRef {
            name: policy.policy.policy.name.clone(),
            version: policy.policy.policy.version.clone(),
            digest: policy.digest.clone(),
            path: policy.path.clone(),
            layers: vec![],
        },
        subjects: reports.iter().map(|r| r.subject.clone()).collect(),
        sources: reports.iter().flat_map(|r| r.sources.clone()).collect(),
        evidence: opts.evidence.clone(),
        protection,
        rules,
        reasons,
        warnings,
        trace_id: crate::telemetry::trace_id(),
        decision_digest: String::new(),
        signature: None,
    };
    d.seal()?;
    Ok(d)
}

/// Whether `s` has the form of a full git object id (SHA-1 or SHA-256).
pub(crate) fn is_commit_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Binds an evidence report to the change being gated (v1.0.0-rc.1).
///
/// A seal shows that a report was not edited; it does not show that the
/// report is about the code the gate is judging. When the report is about
/// the repository at `repo`, it must be about what is checked out now:
///
/// - A verification report records the commit it scanned (`git_commit`).
///   That commit must be `HEAD` of the work tree containing the report's
///   root when the root lies inside the gated tree (so a submodule's report
///   is compared with the submodule), and of the gated repository otherwise.
///   A commit the repository does not contain (a shallow clone, or another
///   repository) cannot be confirmed, and is stale too: a verification
///   report is evidence about this change or about nothing.
/// - A verification report whose root lies inside the work tree must still
///   match the scanned source: its `source_tree_hash` is recomputed as
///   `check-proof` does. Other inputs (test data, scripts) are checked
///   through the input-tree digest: the report itself, a policy file or a
///   decision written into the tree after `verify` is not a change to the
///   code under test, and an edit of a file git tracks is.
/// - No comparison depends on what another one gave (1.0.0-rc.11): a report
///   made with another configuration than that here still has to have its
///   commit without source files beside it. One that names no commit counts
///   while the configuration, the sources and the other inputs are all seen
///   to be those that it recorded. What is known to differ makes it stale,
///   and what cannot be told is a reason of [`bind_evidence`].
/// - An acceptance report whose subject `version` is a full commit id the
///   repository contains must name `HEAD`. One the repository does not
///   contain is about something else (a model, another repository) and is
///   left as it is.
///
/// Stale evidence is graded `broken`, with a note that says `stale` and
/// names both commits, and every passing or informational check becomes
/// inconclusive, so the policy's `on_inconclusive` decides; it is never
/// silently accepted. A `repo` that is not a git work tree is left alone.
pub fn check_evidence_freshness(
    report_path: &Path,
    report: &mut AcceptanceReport,
    integrity: &mut EvidenceIntegrity,
    repo: &Path,
) -> Result<()> {
    bind_evidence(report_path, report, integrity, Some(repo)).map(drop)
}

/// [`check_evidence_freshness`], and why the report could not be compared
/// with the gated commit, if it could not (1.0.0-rc.3): there is no
/// repository, or git refuses it, or the repository does not contain the
/// commit, or a verification report that names none is not seen to be about
/// this tree, or an AegisQ report about code or another report about software
/// names none, or the report was made on a work tree with uncommitted edits
/// (1.0.0-rc.14: also where that tree is the one here). By default such a
/// report counts, with a warning, since it may
/// be about something else; a strict decision leaves it unresolved
/// ([`GateOptions::unbound`]).
/// A report that is stale is graded `broken` and needs no reason here.
///
/// An acceptance report whose subject is not software (a model's `version`
/// may look like a commit id) claims nothing to compare. An AegisQ report
/// about infrastructure code must, because AegisQ does not record what it
/// scanned and the importer can say (`import aegisq --commit`).
pub fn bind_evidence(
    report_path: &Path,
    report: &mut AcceptanceReport,
    integrity: &mut EvidenceIntegrity,
    repo: Option<&Path>,
) -> Result<Option<String>> {
    let named = format!(
        "{} (about {})",
        report_path.display(),
        report.subject.name.escape_debug()
    );
    let opened = match repo {
        Some(r) => repo_toplevel(r).map_err(|e| format!("{e:#}")),
        None => Err("no repository was given".to_string()),
    };
    let raw = std::fs::read_to_string(report_path)
        .with_context(|| format!("Failed to read report {}", report_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("{} is not valid JSON", report_path.display()))?;
    let is_acceptance = value.get("checks").is_some() && value.get("subject").is_some();
    let str_at = |p: &str| {
        value
            .pointer(p)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let commit_id = str_at("/subject/version")
        .filter(|v| is_commit_id(v))
        .map(str::to_ascii_lowercase);
    // A remediation is about the commit that its fresh decision judged,
    // whatever is its subject.
    let remediation = super::remediation::judged_by(report).filter(|j| j.code != Some(false));
    let judged = remediation.as_ref().and_then(|j| j.commit.clone());
    let commit_id = judged.or(commit_id);
    // From before 1.0.0-rc.13, about a model or a cluster: there may have
    // been code beside it.
    let untold = remediation.as_ref().is_some_and(|j| j.code.is_none());
    let software = report.subject.kind == SubjectKind::Software;
    let configuration = is_about_configuration(report, commit_id.is_some());
    let about_code = software || configuration || remediation.is_some();
    // The directory a verification report describes, original or converted,
    // when it lies inside the gated work tree. Then its files are compared,
    // whatever is known of its commit.
    let top_canon = opened.as_ref().ok().map(|top| canonical_or_same(top));
    let root = report
        .scanned
        .as_ref()
        .and_then(|s| PathBuf::from(&s.root).canonical().ok())
        .filter(|r| top_canon.as_ref().is_some_and(|top| r.starts_with(top)));
    // Why the commit does not say that the report is about this change.
    let mut unplaced = None;
    if is_acceptance && commit_id.is_none() {
        let from_aegisq = report
            .sources
            .iter()
            .any(|s| super::import::aegisq::is_about_code(&s.kind));
        unplaced = if remediation.is_some() {
            Some(format!(
                "{named} does not say which commit its fresh decision judged: gate the fix with --diff, and run `codeproof remediation` again with that decision"
            ))
        } else if from_aegisq {
            Some(format!(
                "{named} does not say which commit AegisQ scanned (import it with --commit)"
            ))
        } else if software {
            Some(format!(
                "{named} is about software and does not say which commit (its subject's version is not a full commit id)"
            ))
        } else if configuration {
            Some(format!(
                "{named} is about configuration and does not say of which commit (make it with --commit)"
            ))
        } else {
            None
        };
        if root.is_none() {
            return Ok(unplaced);
        }
    }
    let top = match opened {
        Ok(t) => t,
        Err(why) => {
            return Ok((!is_acceptance || about_code)
                .then(|| format!("{named} cannot be compared with the gated commit: {why}")));
        }
    };
    let mut stale = Vec::new();
    let mut commit = commit_id;
    // A submodule has its own HEAD.
    let owner = root.as_deref().filter(|_| !is_acceptance);
    let owner = owner
        .and_then(|r| repo_toplevel(r).ok())
        .unwrap_or_else(|| top.clone());
    let head = crate::git::resolve_commit(&owner, "HEAD").ok();
    let at = head.as_deref().unwrap_or("no commit");
    if !is_acceptance {
        commit = str_at("/git_commit").map(str::to_ascii_lowercase);
    }
    if let Some(c) = &commit {
        match crate::git::resolve_commit(&owner, c) {
            Ok(resolved) if Some(&resolved) == head.as_ref() => {}
            _ if untold => {
                let strictly = match report.subject.kind {
                    SubjectKind::Infrastructure => "gate the fix with `gate --strict` and ",
                    _ => "",
                };
                return Ok(Some(format!(
                    "{named} rests on a decision at commit {c}, the repository at {} is at {at}, and it does not say whether that decision was about code: {strictly}run `codeproof remediation` again",
                    owner.display()
                )));
            }
            Ok(_) => stale.push(format!(
                "the report is for commit {c}, but the repository at {} is at {at}",
                owner.display()
            )),
            Err(_) if is_acceptance => {
                unplaced = about_code.then(|| {
                    format!(
                        "{named} is for commit {c}, which the gated repository at {} does not contain",
                        top.display()
                    )
                });
                if root.is_none() {
                    return Ok(unplaced);
                }
            }
            Err(_) => stale.push(format!(
                "the report is for commit {c}, which the repository at {} (at {at}) does not contain, so it cannot be confirmed as this change",
                owner.display()
            )),
        }
    } else if root.is_none() {
        return Ok(Some(format!(
            "{named} records no commit, and describes a directory outside the gated repository. {MAKE_GIT_USABLE}"
        )));
    }
    // The uncommitted files of the scanned tree, if they are still as they
    // were: the tree is then the one that was scanned, with more in it.
    let mut kept = None;
    let mut same_tree = false;
    if stale.is_empty()
        && let (Some(root), Some(scanned)) = (&root, report.scanned.clone())
    {
        let compared = crate::artifact::compare_tree(
            root,
            None,
            &scanned.source_tree_hash,
            &scanned.config_digest,
            None,
        )
        .and_then(|fresh| {
            let recorded = scanned.input_tree_digest.as_deref();
            let inputs = crate::artifact::compare_inputs(root, recorded, report_path)?;
            Ok((fresh, inputs))
        });
        let (fresh, inputs) = compared.with_context(|| {
            format!(
                "Failed to recompute the tree digests of {} for {}",
                root.display(),
                report_path.display()
            )
        })?;
        let same_inputs = matches!(inputs, Inputs::Same { .. });
        let recorded = !matches!(inputs, Inputs::NotRecorded);
        if let (Some(files), Some(digest)) = (&scanned.uncommitted, &scanned.uncommitted_digest) {
            kept = crate::artifact::still_uncommitted(root, files, digest);
        }
        same_tree = kept.is_some() || (fresh.config_fresh && fresh.source_fresh && same_inputs);
        let kept = kept.as_deref().unwrap_or_default();
        let of = commit.as_deref().unwrap_or("not recorded");
        if fresh.config_fresh && !fresh.source_fresh {
            stale.push(format!(
                "the scanned source under {} changed since the report was written (commit {of})",
                root.display(),
            ));
        } else if !same_inputs && (recorded || scanned.git_dirty == Some(false)) {
            // Other inputs (test data, scripts). What git does not track is
            // no edit: the report itself, a policy or a decision written
            // into the tree afterwards.
            let edited = tracked_edits(root, report_path, kept);
            if !edited.is_empty() {
                stale.push(format!(
                    "tracked files under {} changed since the report was written (commit {of}): {}",
                    root.display(),
                    edited.join(", ")
                ));
            }
        }
        if stale.is_empty() && commit.is_none() {
            let other_config = "its configuration is not the one here (codeproof.toml changed, or `verify --config` named another)";
            let other_sources = "the sources that it scanned are not known to be those here";
            let unseen = [
                (!fresh.config_fresh).then(|| other_config.to_string()),
                (!fresh.source_fresh).then(|| other_sources.to_string()),
                match &inputs {
                    Inputs::Same { .. } => None,
                    Inputs::Differ(loose) => Some(other_files(loose)),
                    Inputs::NotRecorded => {
                        Some("it does not record the files that the tests may read".to_string())
                    }
                },
            ];
            let unseen: Vec<String> = unseen.into_iter().flatten().collect();
            if !unseen.is_empty() {
                return Ok(Some(format!(
                    "{named} names no commit, so it counts for this tree only while nothing has changed, and that is not seen: {}. {MAKE_GIT_USABLE}",
                    unseen.join("; ")
                )));
            }
            if let Inputs::Same { unrecorded, .. } = &inputs
                && !unrecorded.is_empty()
            {
                let files: Vec<&str> = unrecorded.iter().map(String::as_str).collect();
                let what = format!(
                    "{}, which git tracks although an ignore pattern or a default exclude (`build/`, `target/`) names it",
                    few(&files)
                );
                super::evidence::limit(report, not_recorded(&what));
            }
            if *root != canonical_or_same(&owner) {
                let what = format!("what lies outside of {}", root.display());
                super::evidence::limit(report, not_recorded(&what));
            }
        }
        // With another configuration it is not known which sources there
        // were. It is, that the commit has them: so none may be beside it that
        // the report did not have as well.
        let seen_all = matches!(inputs, Inputs::Same { more: false, .. });
        if stale.is_empty()
            && unplaced.is_none()
            && !(fresh.config_fresh || fresh.source_fresh || seen_all)
        {
            let beside = sources_beside(root, kept);
            if !beside.is_empty() {
                let beside: Vec<&str> = beside.iter().map(String::as_str).collect();
                return Ok(Some(format!(
                    "{named} was made with another configuration, and source files are here that its commit does not have: {}. Commit them and verify again. For generated code, list it under `[project] exclude` in {}, which is the configuration that a gate reads: it does not know the one that `verify --config` named",
                    few(&beside),
                    root.join("codeproof.toml").display()
                )));
            }
        }
    }
    // A commit does not name what was scanned if there was more in the tree,
    // also where that tree is the one here: what gets merged is the commit,
    // and nobody ran that. A step that repairs the tree before `verify` hid a
    // broken one (1.0.0-rc.13 audit).
    if stale.is_empty()
        && commit.is_some()
        && unplaced.is_none()
        && let Some(scanned) = &report.scanned
        && scanned.git_dirty != Some(false)
        && scanned.uncommitted.as_ref().is_none_or(|u| !u.is_empty())
    {
        let top = root.as_ref().and_then(|root| repo_toplevel(root).ok());
        let by_mode = top.map(|top| crate::git::mode_only_edits(&top));
        let by_mode = by_mode.unwrap_or_default();
        let name = |f: &String| match by_mode.contains(f) {
            true => format!("{f} (mode only)"),
            false => f.clone(),
        };
        let files = scanned.uncommitted.as_deref().unwrap_or_default();
        let names: Vec<String> = files.iter().map(name).collect();
        let what = match names.is_empty() {
            true => String::new(),
            false => format!(" ({})", names.join(", ").escape_debug()),
        };
        let mode = match names.iter().zip(files).any(|(name, f)| name != f) {
            true => {
                " (of one with `mode only`, the executable bit: `git update-index --chmod=+x <file>`, or `-x`)"
            }
            false => "",
        };
        let since = match (&root, &scanned.input_tree_digest) {
            _ if same_tree => {
                "and its commit does not have them: what it shows is this tree, not the commit"
            }
            (None, _) => "and that tree is not the one judged here",
            (_, None) => "and it does not record all of them",
            _ => "and they are not the same any more",
        };
        let mut limits = report.limitations.iter();
        if limits.any(|l| l.starts_with(crate::artifact::HEAD_MOVED)) {
            let what = match what.as_str() {
                "" => " (which files differ is not known)",
                files => files,
            };
            return Ok(Some(format!(
                "{named} does not speak for the commit that it names: HEAD moved while its tests ran, and before that the work tree was another one{what}. Let the test script leave HEAD where it is, then verify and gate again"
            )));
        }
        return Ok(Some(format!(
            "{named} was made on a work tree with uncommitted changes{what}, {since}. Commit them{mode}, then verify and gate again. What only a run writes: take it out of git (`git rm --cached <file>`) and have git ignore it. List generated code that stays out of the commit in [project].exclude"
        )));
    }
    // Of a report that was made elsewhere, the commit is all that is known,
    // and here is more than that.
    if stale.is_empty() && root.is_none() && (!is_acceptance || about_code) {
        let edited = tracked_edits(&canonical_or_same(&top), report_path, &[]);
        if !edited.is_empty() {
            return Ok(Some(format!(
                "{named} is about the commit alone, and tracked files are edited here: {}. Commit them and verify again",
                edited.join(", ")
            )));
        }
    }
    if !stale.is_empty() {
        let why = format!("stale: {}", stale.join("; "));
        integrity.integrity = Integrity::Broken;
        integrity.note = Some(match integrity.note.take() {
            Some(n) if !n.is_empty() => format!("{why}; {n}"),
            _ => why.clone(),
        });
        super::evidence::demote(report, &why);
        return Ok(None);
    }
    Ok(unplaced)
}

/// What to do about a verification report that names no commit.
const MAKE_GIT_USABLE: &str = "Make git usable where `verify` runs (install it, or name the checkout in git's `safe.directory`) and verify again";

/// What a verification report that names no commit does not show.
fn not_recorded(what: &str) -> String {
    format!(
        "the report names no commit and does not record {what}: a change there is not seen. {MAKE_GIT_USABLE}"
    )
}

/// That the files are not those of a report. Which ones it had is not known,
/// only which of them git does not track: `loose`, the newest first.
fn other_files(loose: &[String]) -> String {
    let differ = "the files here are not those that it recorded".to_string();
    if loose.is_empty() {
        return differ;
    }
    let loose: Vec<&str> = loose.iter().map(String::as_str).collect();
    format!(
        "{differ}. Git does not track {} (the last written first): a file that each run writes again, as a log, is not the same after the next one. Have git ignore it, or name it in `[project] results` if it holds test results",
        few(&loose)
    )
}

fn canonical_or_same(path: &Path) -> PathBuf {
    path.canonical().unwrap_or_else(|_| path.to_path_buf())
}

/// The source files under `root` that are not in the commit, apart from
/// those `kept`.
fn sources_beside(root: &Path, kept: &[String]) -> Vec<String> {
    let found = repo_toplevel(root).ok().and_then(|top| {
        let files = crate::artifact::uncommitted_files(root, None)?;
        Some((files, canonical_or_same(&top)))
    });
    let Some((mut files, top)) = found else {
        return vec!["(git could not say which)".to_string()];
    };
    files.retain(|f| !kept.contains(f) && top.join(f).starts_with(root));
    files
}

/// How the notes of [`note_directories`] begin.
const ABOUT: &str = "about the directory ";
const MADE_IN: &str = "was made in ";
const OTHERWISE: &str = "made with another configuration";

/// Says of each verification report which directory of the repository at
/// `repo` it is about, in its `evidence` note, and returns a warning if none is
/// about all of it: a report of `tools/x` was taken for one of the repository
/// (1.0.0-rc.9 audit).
///
/// A report has the directory it was made in, in full, which another checkout,
/// or another part of this one in a container, can have as well. So what it
/// says is believed of a directory with the same sources: the one of that path
/// here, the top, or one that the end of the path names. A checkout inside of
/// this one is another, unless it is a submodule. Where none has the same
/// sources, all that is said is that it is not known. That the configuration
/// is not the one of that directory is said as well: a copy elsewhere can have
/// the same sources and be tested in another way.
pub fn note_directories(
    repo: &Path,
    reports: &[AcceptanceReport],
    evidence: &mut [EvidenceIntegrity],
) -> Option<String> {
    let top = repo_toplevel(repo).ok()?.canonical().ok()?;
    // Each directory is read once, however many reports there are.
    let mut known: std::collections::HashMap<String, Option<(String, String)>> = Default::default();
    let sources = |dir: &String| {
        let full = top.join(dir);
        let part = full.is_dir()
            && (repo_toplevel(&full).ok()?.canonical().ok()? == top
                || index_gitlink(&top, dir).ok()?.is_some());
        part.then(|| crate::artifact::tree_digests(&full, None).ok())
            .flatten()
    };
    let (mut only, mut whole, mut unknown) = (Vec::new(), false, false);
    for (report, evidence) in reports.iter().zip(evidence) {
        let Some(scanned) = &report.scanned else {
            continue;
        };
        let real = PathBuf::from(&scanned.root).canonical().ok();
        let inside = real.as_deref().and_then(|r| r.strip_prefix(&top).ok());
        let root = scanned.root.replace('\\', "/");
        let ends = root.match_indices('/').map(|(at, _)| &root[at + 1..]);
        let ends = ends.filter(|end| !end.is_empty() && !end.split('/').any(|c| c == ".."));
        let about = inside
            .map(crate::paths::to_slash)
            .into_iter()
            .chain([String::new()])
            .chain(ends.map(String::from))
            .find(|dir| {
                let sources = known.entry(dir.clone()).or_insert_with_key(sources);
                let sources = sources.as_ref().map(|(sources, _)| sources);
                sources == Some(&scanned.source_tree_hash)
            });
        let config = about.as_ref().and_then(|dir| known[dir].as_ref());
        let same = config.is_none_or(|(_, config)| *config == scanned.config_digest);
        let note = match about.as_deref() {
            Some("") => {
                whole = true;
                if same {
                    continue;
                }
                format!("{OTHERWISE} than that of this repository")
            }
            Some(dir) => {
                only.push(format!("{} is {ABOUT}{dir} alone", evidence.path));
                let otherwise = format!(", {OTHERWISE} than the one there");
                let otherwise = if same { "" } else { &otherwise };
                format!("{ABOUT}{dir} alone{otherwise}")
            }
            None => {
                unknown = true;
                let note = format!(
                    "{MADE_IN}{}, and no directory here that this can mean has the same sources: which one it is about is not known",
                    scanned.root
                );
                only.push(evidence.path.clone());
                note
            }
        };
        evidence.note = Some(match evidence.note.take() {
            Some(n) if !n.is_empty() => format!("{n}; {note}"),
            _ => note,
        });
    }
    let only: Vec<&str> = only.iter().map(String::as_str).collect();
    (!whole && !only.is_empty()).then(|| {
        let (what, then) = match unknown {
            true => ("it is not known whether a", "if none is, "),
            false => ("no", ""),
        };
        format!(
            "{what} report is about the whole repository ({}): {then}what a change does elsewhere was not verified. Have the policy name what must be there (`checks = \"requirement.ID\"`)",
            few(&only)
        )
    })
}

/// Whether a report judges configuration as it is written in files: a plan
/// or manifests, or what a policy engine said of them. One that observed a
/// cluster is about what runs there, which no commit names; if it was
/// `stated` to be of a commit all the same, it is held to that.
fn is_about_configuration(report: &AcceptanceReport, stated: bool) -> bool {
    use super::{import::policy_engine, manifests};
    let of = |kinds: &[&str]| {
        let mut sources = report.sources.iter();
        sources.any(|s| kinds.contains(&s.kind.as_str()))
    };
    let from_files = (of(manifests::SOURCES) || of(policy_engine::SOURCES))
        && report.checks.iter().any(|c| c.kind == EvidenceKind::Static);
    from_files || (stated && (of(&[manifests::LIVE]) || of(policy_engine::SOURCES)))
}

/// States which commit an imported report about code or configuration is
/// for, when its tool does not record one. `commit` has to be a full commit id.
pub fn state_commit(report: &mut AcceptanceReport, commit: &str) -> Result<()> {
    if !is_commit_id(commit) {
        anyhow::bail!("--commit takes a full commit id (`git rev-parse HEAD`), not {commit:?}");
    }
    report.subject.version = Some(commit.to_ascii_lowercase());
    report.limitations.push(format!(
        "commit {commit} was stated when the report was imported: the tool does not record which commit it checked"
    ));
    Ok(())
}

/// Tracked files under `root` that differ from `HEAD`, apart from CodeProof's
/// own `.codeproof/` directory, `report` itself and those that are as the
/// report `kept` them (at most five, then a count).
fn tracked_edits(root: &Path, report: &Path, kept: &[String]) -> Vec<String> {
    let edits = repo_toplevel(root).and_then(|top| Ok((crate::git::tracked_edits(&top)?, top)));
    let (mut out, top) = match edits {
        Ok(found) => found,
        // Not knowing is not the same as nothing edited.
        Err(e) => return vec![format!("({e:#}, so local edits are unknown)")],
    };
    let top = top.canonical().unwrap_or(top);
    let report = report.canonical().ok();
    let kept: std::collections::HashSet<&String> = kept.iter().collect();
    out.retain(|path| {
        let full = top.join(path);
        full.starts_with(root)
            && !kept.contains(path)
            && (report.is_none() || full.canonical().ok() != report)
    });
    if out.len() > 5 {
        let more = out.len() - 5;
        out.truncate(5);
        out.push(format!("and {more} more"));
    }
    out
}

/// One record of `git diff --raw`: a file that differs between two states.
struct Differs {
    path: String,
    modes: [String; 2],
    /// The second is all zeros where git has no object for it: the file in
    /// the work tree differs from the index.
    objects: [String; 2],
    status: String,
}

/// The files that differ between the states that `between` names, as options
/// and arguments of `git diff`: two commits, `--cached` and one, one and the
/// work tree, or, with none, the index and the work tree.
fn differences(top: &Path, index: &OpenIndex, between: &[&str]) -> Result<Vec<Differs>> {
    let options = ["diff", "--raw", "--no-abbrev", "-z", "--no-renames"];
    let trees = [crate::git::IGNORE_SUBMODULE_TREES];
    let raw = git_text(
        top,
        index,
        &[&options[..], &trees, between, &["--"]].concat(),
    )?;
    let mut out = Vec::new();
    // `:<old mode> <new mode> <old id> <new id> <status>` NUL `<path>` NUL
    let mut fields = raw.split('\0');
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let meta: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let [was, is, old, new, status] = meta[..] else {
            anyhow::bail!("git diff --raw wrote a line that is none: {meta:?}");
        };
        out.push(Differs {
            path: path.to_string(),
            modes: [was.to_string(), is.to_string()],
            objects: [old.to_string(), new.to_string()],
            status: status.to_string(),
        });
    }
    Ok(out)
}

/// Those of `found`, the differences of some state to the work tree, that are
/// more than what a checkout makes of a file. Of a file that git was told not
/// to look at, it cannot know that a checkout turned its line ends.
fn really_different(top: &Path, index: &OpenIndex, mut found: Vec<Differs>) -> Vec<Differs> {
    let marked = found.iter().filter(|d| {
        let edited = d.status == "M" && d.modes[0] == d.modes[1] && d.modes[0].starts_with("100");
        edited && index.marked(&d.path)
    });
    let marked: Vec<(&str, &str)> = marked
        .map(|d| (d.path.as_str(), d.objects[0].as_str()))
        .collect();
    // Not known to be the same is changed.
    let turned = only_line_ends(top, &marked).unwrap_or_default();
    found.retain(|d| !turned.contains(&d.path));
    let maybe: std::collections::HashMap<String, Option<String>> = found
        .iter()
        .filter(|d| {
            d.status == "M" && d.modes[0] == d.modes[1] && d.objects[1].bytes().all(|b| b == b'0')
        })
        .map(|d| (d.path.clone(), Some(d.objects[0].clone())))
        .collect();
    if !maybe.is_empty() {
        let same = crate::git::as_checked_out(top, crate::git::hardened_git, Some(index), &maybe);
        found.retain(|d| !same.contains(&d.path));
    }
    found
}

/// Those of `files`, each a path and an object, that differ from the object
/// in their line ends at most. One git process answers for all, and one
/// answer at a time is held.
fn only_line_ends(top: &Path, files: &[(&str, &str)]) -> Result<std::collections::HashSet<String>> {
    use std::io::{BufRead, Read};
    let mut same = std::collections::HashSet::new();
    if files.is_empty() {
        return Ok(same);
    }
    let list: String = files.iter().flat_map(|(_, id)| [*id, "\n"]).collect();
    let mut git = crate::git::hardened_git(top)
        .args(["cat-file", "--batch"])
        .stdin(crate::git::input(list.as_bytes())?)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut answers = std::io::BufReader::new(git.stdout.take().context("no output")?);
    let mut read = || -> Result<()> {
        for (path, _) in files {
            // `<id> blob <size>` LF `<content>` LF, or `<id> missing` LF
            let mut head = String::new();
            answers.read_line(&mut head)?;
            let Some((_, size)) = head.trim_end().split_once(" blob ") else {
                anyhow::ensure!(head.ends_with(" missing\n"), "git cat-file wrote {head:?}");
                continue;
            };
            let size: usize = size.parse()?;
            let mut content = Vec::new();
            answers
                .by_ref()
                .take(size as u64 + 1)
                .read_to_end(&mut content)?;
            anyhow::ensure!(content.pop() == Some(b'\n') && content.len() == size);
            let now = std::fs::read(top.join(path));
            if now.is_ok_and(|now| super::trust::same(&now, &content)) {
                same.insert(path.to_string());
            }
        }
        Ok(())
    };
    let done = read();
    drop(answers);
    git.wait()?;
    done.map(|()| same)
}

fn git_text(top: &Path, index: &OpenIndex, args: &[&str]) -> Result<String> {
    let mut git = crate::git::hardened_git(top);
    index.use_in(&mut git);
    let o = git
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {}", args.join(" ")))?;
    if !o.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// What differs from the commit `base` in the commit that is checked out and
/// in the index.
fn committed_or_staged(top: &Path, index: &OpenIndex, base: &str) -> Result<[Vec<Differs>; 2]> {
    let committed = match crate::git::resolve_commit(top, "HEAD") {
        Ok(head) if head != base => differences(top, index, &[base, &head])?,
        // None yet, or the base itself.
        _ => Vec::new(),
    };
    Ok([committed, differences(top, index, &["--cached", base])?])
}

/// For the files whose state in the commit or in the index is neither that of
/// the commit `base` nor that of the work tree: what it is.
///
/// To be deleted is a state like any other. Git compares no file with the
/// work tree that the commit (or the index) does not have, so a file that a
/// commit deletes, and that a step before the gate wrote again, passed with
/// the approval of its content.
fn beside_work_tree(
    root: &Path,
    base: &str,
) -> Result<std::collections::HashMap<String, Vec<String>>> {
    let top = repo_toplevel(root)?;
    let mut out = std::collections::HashMap::<String, Vec<String>>::new();
    let index = OpenIndex::new(&top)?;
    let changed = committed_or_staged(&top, &index, base)?;
    for (what, state, changed) in [
        ("commit", &["HEAD"][..], &changed[0]),
        ("index", &[], &changed[1]),
    ] {
        if changed.is_empty() {
            continue;
        }
        let here = really_different(&top, &index, differences(&top, &index, state)?);
        let here: std::collections::HashSet<&str> = here.iter().map(|d| d.path.as_str()).collect();
        let apart = |d: &&Differs| {
            here.contains(d.path.as_str()) || (d.status == "D" && is_there(&top.join(&d.path)))
        };
        for d in changed.iter().filter(apart) {
            let content = format!("{what}:{} {}", d.modes[1], d.objects[1]);
            out.entry(d.path.clone()).or_default().push(content);
        }
    }
    Ok(out)
}

/// Whether the work tree has a file, a link or a repository here. Another
/// directory took the place of a file, and git names the files in it.
fn is_there(path: &Path) -> bool {
    let repository = || std::fs::symlink_metadata(path.join(".git")).is_ok();
    std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir() || repository())
}

/// Repository-relative paths changed since `base_ref`: those that differ from
/// it in the commit that is checked out, in the index or in the work tree,
/// and those that are new there.
///
/// Each of the three counts by itself. A build of the commit gets what is
/// committed, whatever lies in the work tree: with a protected file put back
/// there after the commit, the gate saw no change (1.0.0-rc.9 review). That a
/// file only looks edited ([`crate::git::as_checked_out`]) is said of the
/// work tree, and never of the other two.
pub fn changed_paths_since(root: &Path, base_ref: &str) -> Result<Vec<String>> {
    // Run at the top level: from a subdirectory, `ls-files --others` only
    // lists that subdirectory and the policy could sit outside it.
    let top = repo_toplevel(root)?;
    let base = crate::git::resolve_commit(&top, base_ref)?;
    let index = OpenIndex::new(&top)?;
    let kept = committed_or_staged(&top, &index, &base)?
        .into_iter()
        .flatten();
    let mut out: Vec<String> = kept.map(|d| d.path).collect();
    let here = really_different(&top, &index, differences(&top, &index, &[&base])?);
    out.extend(here.into_iter().map(|d| d.path));
    let new = git_text(
        &top,
        &index,
        &[
            "ls-files",
            "-z",
            "--full-name",
            "--others",
            "--exclude-standard",
        ],
    )?;
    out.extend(new.split('\0').filter(|p| !p.is_empty()).map(String::from));
    out.extend(crate::git::dirty_submodules(&top)?);
    out.sort();
    out.dedup();
    Ok(out)
}

/// The paths in a list of changed files: separated by NUL if there is one
/// (`git diff -z`), else one per line. A line git quoted, because the name
/// is not plain ASCII, is decoded: `"golden/\\303\\251.jsonl"` is not a path
/// under `golden/` (1.0.0-rc.3 audit). A UTF-16 list, as Windows PowerShell
/// writes with `>`, is decoded; one that is neither is refused, because its
/// protected paths would go unseen.
pub fn parse_changed_files(list: &[u8]) -> Result<Vec<String>> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let utf16 = |b: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16(&units)
            .ok()
            .filter(|s| b.len().is_multiple_of(2) && !s.contains('\0'))
            .context("the list of changed files is not text; write it as UTF-8")
    };
    if let Some(rest) = list.strip_prefix(&[0xff, 0xfe]) {
        return parse_changed_files(utf16(rest, u16::from_le_bytes)?.as_bytes());
    }
    if let Some(rest) = list.strip_prefix(&[0xfe, 0xff]) {
        return parse_changed_files(utf16(rest, u16::from_be_bytes)?.as_bytes());
    }
    let list = list.strip_prefix("\u{feff}".as_bytes()).unwrap_or(list);
    if let Some(records) = list
        .strip_suffix(&[0])
        .or(list.contains(&0).then_some(list))
    {
        let records: Vec<&[u8]> = records.split(|b| *b == 0).collect();
        // git writes no empty name and none that is one line break. UTF-16
        // and UTF-32 without a mark do, and names of one letter each.
        let letters = records.len() > 1 && records.iter().all(|r| r.len() == 1);
        if letters || records.iter().any(|r| matches!(r, [] | [b'\n'] | [b'\r'])) {
            anyhow::bail!(
                "the list of changed files is neither UTF-8 nor a list `git diff --name-only -z` writes; write it as UTF-8, or use --diff"
            );
        }
        return Ok(records.into_iter().map(text).collect());
    }
    let mut out = Vec::new();
    for line in list.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(name) = unquote_path(trimmed) {
            out.push(text(&name));
            continue;
        }
        // git quotes a name that holds a tab, so this is another format.
        if trimmed.contains(&b'\t') {
            anyhow::bail!(
                "the list of changed files must hold one path per line, as `git diff --name-only` writes it; this line holds more: {:?}",
                text(trimmed)
            );
        }
        // A name may itself end with a space.
        out.push(text(trimmed));
        if trimmed.len() != line.len() {
            out.push(text(line));
        }
    }
    out.dedup();
    Ok(out)
}

const HOW: &str = "write one path per line, relative to the top of the repository, as `git diff --name-only --no-relative` does, or use --diff";

/// Refuses an entry of a list of changed files that cannot be a path from
/// the top of the repository, whatever is there.
fn inside_repository(p: &str) -> Result<()> {
    let drive = p.as_bytes().get(1) == Some(&b':') && p.as_bytes()[0].is_ascii_alphabetic();
    if p.starts_with('/') || p.starts_with("\\\\") || drive || p.contains("://") {
        anyhow::bail!("the list of changed files holds an absolute path or URL, {p:?}; {HOW}");
    }
    if p.split(['/', '\\']).any(|c| c == "..") {
        anyhow::bail!(
            "the list of changed files holds {p:?}, which goes up a directory (`..`); {HOW}"
        );
    }
    Ok(())
}

/// Whether an entry has the marks of another format than a list of paths.
fn looks_like_another_format(p: &str) -> bool {
    let words = p.split_whitespace().collect::<Vec<_>>();
    p.trim_start().starts_with(['\'', '"', '{'])
        || p.trim_start().starts_with("[\"")
        || matches!(p.trim(), "[" | "]" | "[]")
        || ["diff --git ", "--- ", "+++ ", "@@ ", "- ", "* ", "deleted:", "modified:"]
            .iter()
            .any(|m| p.trim_start().starts_with(m))
        // `M path`, ` M path`, `?? path`, `R100 path`.
        || (words.len() > 1
            && words[0].len() <= 4
            && words[0].starts_with(['M', 'A', 'D', 'R', 'C', 'T', 'U', '?', '!'])
            && words[0][1..]
                .chars()
                .all(|c| "MADRCTU?!".contains(c) || c.is_ascii_digit()))
}

/// Refuses a list of changed files that is in another form than one path per
/// line: read as paths, its lines name no protected file. A name that does
/// not exist is not wrong by itself (the change may delete it), but one is
/// when a file is named within it, or it has the marks of another format,
/// or the history of the repository does not know it.
pub fn check_changed_files(root: &Path, listed: &[String]) -> Result<()> {
    let there = |p: &str| std::fs::symlink_metadata(root.join(p)).is_ok();
    let file = |p: &str| {
        !p.is_empty()
            && !Path::new(p).is_absolute()
            && std::fs::symlink_metadata(root.join(p)).is_ok_and(|m| !m.is_dir())
    };
    // A path git has seen, such as a deleted `M1 chip.md`, is one, however
    // much it looks like something else.
    let seen = |p: &str| {
        crate::git::hardened_git(root)
            .args(["--literal-pathspecs", "log", "-1", "--format=%H", "--all"])
            .args(["--", p])
            .output()
            .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
    };
    // Without its history the repository cannot tell a deleted file from
    // another way to write the list, and the list may hide a protected one.
    let full = crate::git::hardened_git(root)
        .args(["rev-parse", "--is-shallow-repository"])
        .output()
        .is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == b"false");
    let shallow = if full {
        ""
    } else {
        ". If it is a deleted file, the repository's history is needed to tell: fetch it (`fetch-depth: 0`)"
    };
    let mut missing = Vec::new();
    for p in listed {
        inside_repository(p)?;
        if there(p) {
            continue;
        }
        missing.push(p.as_str());
        let marked = looks_like_another_format(p);
        let within = std::iter::once(p.replace('\\', "/"))
            .chain(
                p.split([',', ';', '"', '\'', '[', ']', '|'])
                    .chain(p.split_whitespace())
                    .chain(p.split([',', '"', '\'', ' ', '[', ']']))
                    .map(|w| w.trim().to_string()),
            )
            .filter(|w| w != p)
            .find(|w| file(w));
        // `a/x` and `b/x`, as in a patch.
        let prefixed = ["a/", "b/", "c/", "i/", "w/", "o/"]
            .iter()
            .find_map(|m| p.strip_prefix(m))
            .filter(|w| file(w));
        if (marked || within.is_some() || prefixed.is_some()) && seen(p) {
            continue;
        }
        if let Some(w) = within.as_deref().or(prefixed) {
            anyhow::bail!(
                "the list of changed files has the line {p:?}, which is no file here but names {w:?}; {HOW}{shallow}"
            );
        }
        if marked {
            anyhow::bail!(
                "the list of changed files has the line {p:?}, which is no file here and not how a path is written; {HOW}{shallow}"
            );
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    // Deleted, or no path from the top of this repository. Without its
    // history there is nothing to tell by.
    if !full {
        return Ok(());
    }
    // One is enough to show another form (`--relative`, a summary line), so
    // a long list of deleted files is not looked up to its end.
    let unknown = missing.iter().take(100).find(|p| {
        // Listed twice, for a name that ends with a space.
        let bare = p.trim();
        !(bare.len() < p.len() && listed.iter().any(|l| l == bare)) && !seen(p)
    });
    if let Some(p) = unknown {
        anyhow::bail!(
            "the list of changed files names {p:?}, which this repository neither has nor had; {HOW}"
        );
    }
    Ok(())
}

/// The changed paths that a caller of the API passes, held to what `gate
/// --changed-files` holds a list to: each may be a line as `git diff
/// --name-only` prints it, quotes and all, and one that names no file as the
/// policy would is refused. As the lines they are, `"golden/\303\251.json"`
/// and `/repo/golden/x` were under no protected path (1.0.0-rc.6 audit).
///
/// What the entries then name is read by [`plain_changes`].
pub fn listed_changes(root: Option<&Path>, listed: &[String]) -> Result<Listed> {
    // A name in full, as `git diff -z` gives it, may begin with a quote.
    let there = |p: &str| {
        root.is_some_and(|r| {
            !Path::new(p).is_absolute() && std::fs::symlink_metadata(r.join(p)).is_ok()
        })
    };
    let mut out = Vec::with_capacity(listed.len());
    for p in listed {
        if p.trim().is_empty() {
            anyhow::bail!("changed_paths holds an empty path");
        }
        if p.contains('\0') {
            anyhow::bail!("changed_paths holds {p:?}: pass each path on its own");
        }
        if there(p) {
            out.push(p.clone());
        } else if let Some(name) = unquote_path(p.trim().as_bytes()) {
            out.push(String::from_utf8_lossy(&name).into_owned());
        } else if p.contains(['\t', '\n', '\r']) {
            anyhow::bail!(
                "changed_paths must hold one path in each entry, as `git diff --name-only` writes it; this one holds more: {p:?}"
            );
        } else {
            // As Windows spells it.
            out.push(p.replace('\\', "/"));
        }
    }
    plain_changes(root, out)
}

/// The changed paths in the list that `gate --changed-files` is given.
pub fn changed_files(root: &Path, list: &[u8]) -> Result<Listed> {
    plain_changes(Some(root), parse_changed_files(list)?)
}

/// The entries of a list of changed paths, as the gate reads them.
#[derive(Debug, Clone, Default)]
pub struct Listed {
    pub paths: Vec<String>,
    /// Those written as directories. They stand for all that is or was below
    /// them, whether or not anything is there now.
    pub trees: Vec<String>,
}

/// Checks listed paths and puts them in the form that `[protect].paths`
/// have: without empty and `.` segments and without a `/` at the end.
/// `golden//x` and `golden/` were under no protected path, and `keys/./ci.pem`
/// was no trust file (1.0.0-rc.7 review).
fn plain_changes(root: Option<&Path>, listed: Vec<String>) -> Result<Listed> {
    let plain = |p: &str| {
        let segments = p.split('/').filter(|s| !matches!(*s, "" | "."));
        let path = segments.collect::<Vec<_>>().join("/");
        if path.is_empty() {
            anyhow::bail!(
                "the list of changed files holds {p:?}, which names the repository and no path in it; {HOW}"
            );
        }
        Ok((path, p.ends_with('/') || p.ends_with("/.")))
    };
    let mut paths = Vec::with_capacity(listed.len());
    let mut trees = Vec::new();
    for p in &listed {
        inside_repository(p)?;
        let (path, tree) = plain(p)?;
        if tree {
            trees.push(path.clone());
        }
        paths.push(path);
    }
    match root {
        Some(root) => check_changed_files(root, &paths)?,
        // Nothing to look the names up in.
        None => {
            for p in &paths {
                if p.trim() != p || looks_like_another_format(p) {
                    anyhow::bail!(
                        "changed_paths holds {p:?}, which is not how a path is written; {HOW} (a file of that name needs repo_root)"
                    );
                }
            }
        }
    }
    // As Windows spells it, unless a file has that very name.
    for p in paths.iter_mut().filter(|p| p.contains('\\')) {
        if !root.is_some_and(|r| std::fs::symlink_metadata(r.join(&*p)).is_ok()) {
            let (path, tree) = plain(&p.replace('\\', "/"))?;
            if tree {
                trees.push(path.clone());
            }
            *p = path;
        }
    }
    Ok(Listed { paths, trees })
}

/// Undoes git's C-style quoting; `None` if `s` is not a quoted name.
fn unquote_path(s: &[u8]) -> Option<Vec<u8>> {
    let mut rest = s.strip_prefix(b"\"")?.strip_suffix(b"\"")?;
    let mut out = Vec::with_capacity(rest.len());
    while let [first, tail @ ..] = rest {
        rest = tail;
        if *first != b'\\' {
            out.push(*first);
            continue;
        }
        let [escape, tail @ ..] = rest else {
            return None;
        };
        rest = tail;
        out.push(match escape {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'"' | b'\\' => *escape,
            b'0'..=b'3' => {
                let [b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..] = rest else {
                    return None;
                };
                rest = tail;
                (escape - b'0') * 64 + (b - b'0') * 8 + (c - b'0')
            }
            _ => return None,
        });
    }
    Some(out)
}

/// Refuses a policy reached through a symbolic link in a directory that
/// `in_repository` holds for.
pub(crate) fn refuse_linked_policy(
    policy: &Path,
    in_repository: impl Fn(&Path) -> bool,
) -> Result<()> {
    let absolute = std::path::absolute(policy)?;
    let mut walked = PathBuf::new();
    for part in absolute.components() {
        walked.push(part);
        let is_link = std::fs::symlink_metadata(&walked).is_ok_and(|m| m.file_type().is_symlink());
        if is_link
            && walked
                .parent()
                .and_then(|p| p.canonical().ok())
                .is_some_and(|p| in_repository(&p))
        {
            anyhow::bail!(
                "the policy {} is reached through the symbolic link {} inside the repository, which a change could redirect; pass the real file",
                policy.display(),
                walked.display()
            );
        }
    }
    Ok(())
}

/// The policy file's path inside `repo` (`None` when it lies outside), so
/// that changing it counts as a protected change.
///
/// A symbolic link inside the repository is refused: the gate would read
/// and protect the link's target while the change only replaces the link
/// (1.0.0-rc.2 audit).
pub fn policy_repo_path(repo: &Path, policy: &Path) -> Result<Option<String>> {
    let (Ok(repo), Ok(file)) = (repo.canonical(), policy.canonical()) else {
        return Ok(None);
    };
    refuse_linked_policy(policy, |dir| dir.starts_with(&repo))?;
    Ok(file
        .strip_prefix(&repo)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/")))
}

/// The paths changed since `base_ref` that are a submodule in the commit that
/// is checked out, in the index or in the work tree, or were one in
/// `base_ref`, relative to the repository's top level.
pub fn changed_submodules_since(root: &Path, base_ref: &str) -> Result<Vec<String>> {
    let top = repo_toplevel(root)?;
    let base = crate::git::resolve_commit(&top, base_ref)?;
    let index = OpenIndex::new(&top)?;
    let kept = committed_or_staged(&top, &index, &base)?
        .into_iter()
        .flatten();
    let mut out: Vec<String> = kept
        .chain(differences(&top, &index, &[&base])?)
        .filter(|d| d.modes.iter().any(|m| m == "160000"))
        .map(|d| d.path)
        .collect();
    out.extend(crate::git::dirty_submodules(&top)?);
    out.sort();
    out.dedup();
    Ok(out)
}

/// Human-readable decision summary.
pub fn render_decision(d: &Decision) -> String {
    let mut s = String::new();
    // Each piece is one line: names and reasons in it come from the change.
    let mut line = |text: String| {
        s.push_str(&crate::term::sanitize(&text));
        s.push('\n');
    };
    line(format!(
        "Gate decision: {}  (policy {} v{}, {})",
        d.outcome.label(),
        d.policy.name,
        d.policy.version,
        d.policy.digest
    ));
    for subj in &d.subjects {
        line(format!(
            "  subject: {} {}{}",
            subj.kind.label(),
            subj.name,
            subj.digest
                .as_deref()
                .map(|x| format!(" ({})", x))
                .unwrap_or_default()
        ));
    }
    line(format!(
        "  protection: {:?}{}{}",
        d.protection.outcome,
        if d.protection.strict { " (strict)" } else { "" },
        d.protection
            .approved_by
            .as_deref()
            .map(|a| format!(" (protected changes approved by {a})"))
            .unwrap_or_default()
    ));
    for e in &d.evidence {
        let about = e.note.as_deref().and_then(|n| {
            let at = [ABOUT, MADE_IN, OTHERWISE].iter().find_map(|w| n.find(w))?;
            Some(format!(" ({})", &n[at..]))
        });
        let about = about.unwrap_or_default();
        line(format!(
            "  evidence: {} [{}]{}{about}",
            e.path,
            e.integrity.label(),
            match (e.key_id.as_deref(), e.claimed_key()) {
                (_, Some(k)) => format!(" names key {k}, whose signature did not verify"),
                (Some(k), None) => format!(" key {k}"),
                (None, None) => String::new(),
            }
        ));
    }
    for r in &d.rules {
        let mark = match r.outcome {
            RuleOutcome::Satisfied => "ok  ",
            RuleOutcome::Violated => "FAIL",
            RuleOutcome::Unresolved => "??  ",
        };
        line(format!(
            "  [{mark}] {}  ({} check(s))",
            r.rule,
            r.matched_checks.len()
        ));
        for why in &r.reasons {
            line(format!("         {why}"));
        }
    }
    for why in &d.protection.reasons {
        line(format!("  protection: {why}"));
    }
    // The rest: whatever is not a rule's reason or protection's, above.
    for why in &d.reasons {
        let shown = d.protection.reasons.contains(why)
            || d.rules.iter().any(|r| {
                why.strip_prefix(&format!("[{}] ", r.rule))
                    .is_some_and(|w| r.reasons.iter().any(|x| x == w))
            });
        if !shown {
            line(format!("  reason: {}", why));
        }
    }
    for w in &d.warnings {
        line(format!("  warning: {w}"));
    }
    line(format!("  decision digest: {}", d.decision_digest));
    s
}
