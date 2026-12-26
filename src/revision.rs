//! The commit that a name given by a user or an integration means.
//!
//! Git takes `origin/main` for the tag of that name before it takes it for
//! the branch of the remote, so whoever can push a tag chooses what a change
//! is compared with: a base that already holds the change shows none of it
//! (1.0.0-rc.6 audit). One rule for every such name: list each ref it can
//! mean, and go on only if they are all at one commit and none of them takes
//! the place of something that is not here.

use crate::git::hardened_git;
use anyhow::{Context, Result, bail};
use std::path::Path;

/// A ref and the object it points to.
struct Ref {
    name: String,
    object: String,
}

impl Ref {
    fn shown(&self) -> String {
        format!("{} ({})", self.name, short(&self.object))
    }
}

fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

fn list(refs: &[&Ref]) -> String {
    let shown: Vec<String> = refs.iter().map(|r| r.shown()).collect();
    shown.join(", ")
}

const HOW: &str = "give a commit id, or the full name of the ref you mean";

/// Resolves `reference` to a full commit id. The caller has made sure that
/// git cannot take it for an option.
pub(crate) fn resolve(root: &Path, reference: &str) -> Result<String> {
    let missing = || format!("Git ref {reference:?} does not name a commit in this repository");
    let direct = || ask(root, reference)?.with_context(missing);
    // A commit found by its message is chosen by whoever writes messages.
    if reference.starts_with(":/") || reference.contains("^{/") {
        bail!(
            "Git ref {reference:?} looks for a commit by its message, which the change under review can hold too: give a commit id or a ref"
        );
    }
    let at = reference
        .find(['^', '~', ':'])
        .into_iter()
        .chain(reference.find("@{"))
        .min()
        .unwrap_or(reference.len());
    let (name, suffix) = reference.split_at(at);
    if is_full_id(name) {
        return direct();
    }
    let head = matches!(name, "" | "@" | "HEAD");

    if let Some((mark, rest)) = suffix.strip_prefix("@{").and_then(|s| s.split_once('}')) {
        let full = match mark.to_ascii_lowercase().as_str() {
            "u" | "upstream" => Some(followed(root, name, head, "%(upstream)", reference)?),
            "push" => Some(followed(root, name, head, "%(push)", reference)?),
            _ if mark.starts_with('-') && name.is_empty() => {
                // `@{-1}`: the branch, or the commit, checked out before.
                let before = git(
                    root,
                    &["check-ref-format", "--branch", &format!("@{{{mark}}}")],
                )?
                .with_context(missing)?;
                if is_full_id(&before) {
                    return ask(root, &format!("{before}{rest}"))?.with_context(missing);
                }
                Some(format!("refs/heads/{before}"))
            }
            // An entry of the reflog, which is of this clone alone.
            _ if head => return direct(),
            _ => None,
        };
        let Some(full) = full else {
            let found = meant(root, name, reference)?.with_context(missing)?;
            return ask(root, &format!("{}{suffix}", found.name))?.with_context(missing);
        };
        let found = refs_named(root, std::slice::from_ref(&full))?;
        let found = found.first().with_context(|| {
            format!("Git ref {reference:?} stands for {full}, which is not in this repository: fetch it, or give a commit id")
        })?;
        let from = if rest.starts_with("@{") {
            &found.name
        } else {
            &found.object
        };
        return ask(root, &format!("{from}{rest}"))?.with_context(missing);
    }
    if head {
        return direct();
    }
    match meant(root, name, reference)? {
        Some(found) => ask(root, &format!("{}{suffix}", found.object))?.with_context(missing),
        // Not a ref: an abbreviated id, `v1.2-3-gabc1234`, or one of the
        // names that git itself keeps, such as `FETCH_HEAD`.
        // Never a full name: git would take a tag `refs/tags/refs/heads/X_HEAD`
        // for the branch `refs/heads/X_HEAD` that is not there.
        None if !name.starts_with("refs/")
            && (abbreviated(name).is_some()
                || name.ends_with("_HEAD")
                || name.ends_with("/HEAD") && name.contains("worktree")) =>
        {
            direct()
        }
        None => bail!("{}", missing()),
    }
}

/// The one ref that `name` means, or `None` if no ref has that name.
fn meant(root: &Path, name: &str, reference: &str) -> Result<Option<Ref>> {
    // In full, git takes it literally before anything else. A tag can be
    // called `refs/remotes/origin/main`, too.
    if name.starts_with("refs/") {
        return Ok(refs_named(root, &[name.to_string()])?.into_iter().next());
    }
    // As in gitrevisions(7).
    let mut full: Vec<String> = ["refs/", "refs/tags/", "refs/heads/", "refs/remotes/"]
        .iter()
        .map(|space| format!("{space}{name}"))
        .collect();
    full.push(format!("refs/remotes/{name}/HEAD"));
    let remotes = remotes(root)?;
    let elsewhere: Vec<String> = remotes
        .iter()
        .map(|r| format!("refs/remotes/{r}/{name}"))
        .collect();
    let mut wanted = full.clone();
    wanted.extend(elsewhere.iter().cloned());
    let mut found = refs_named(root, &wanted)?;
    let mut others = found.split_off(found.partition_point(|r| full.contains(&r.name)));
    if found.is_empty() {
        return Ok(None);
    }
    let all = |refs: &[Ref]| list(&refs.iter().collect::<Vec<_>>());

    // What the name says it is, if that is more than any name.
    let of_remote: Vec<String> = remotes
        .iter()
        .filter_map(|r| match name.strip_prefix(r.as_str())? {
            "" => Some(format!("refs/remotes/{r}/HEAD")),
            rest => rest
                .starts_with('/')
                .then(|| format!("refs/remotes/{name}")),
        })
        .collect();
    let in_space = ["heads/", "tags/", "remotes/"]
        .iter()
        .any(|s| name.starts_with(s));
    let own = if in_space {
        vec![format!("refs/{name}")]
    } else {
        of_remote
    };
    if !own.is_empty() && !found.iter().any(|r| own.contains(&r.name)) {
        bail!(
            "Git ref {reference:?} reads as {}, which is not in this repository, and here means {}, which anybody who can push may have made: fetch the branch, or {HOW}",
            own[0],
            all(&found)
        );
    }
    if name.ends_with("_HEAD") {
        bail!(
            "Git ref {reference:?} is a name that git keeps for itself, and here is that of {} too: {HOW}",
            all(&found)
        );
    }

    // A tag is not the branch of that name, wherever the branch is.
    if own.is_empty()
        && found.iter().any(|r| r.name.starts_with("refs/tags/"))
        && !found.iter().any(|r| r.name.starts_with("refs/heads/"))
    {
        found.append(&mut others);
    }
    let commits = found
        .iter()
        .map(|r| ask(root, &r.object))
        .collect::<Result<Vec<_>>>()?;
    if commits.iter().any(|c| *c != commits[0]) {
        bail!(
            "Git ref {reference:?} is ambiguous: it can mean {}. They are at different commits: {HOW}, such as {}",
            all(&found),
            found.last().map_or("", |r| &r.name)
        );
    }

    // Shorter than git writes one, it is a name like `2026` or `beef`, and in a
    // repository of some size one commit or another begins with it.
    if let Some((id, in_form)) = abbreviated(name).filter(|(id, _)| id.len() >= 7) {
        let known = git(root, &["rev-parse", &format!("--disambiguate={id}")])?.unwrap_or_default();
        let mut known_commits = Vec::new();
        for object in known.lines().take(64) {
            known_commits.extend(ask(root, object)?);
        }
        if known_commits.iter().any(|c| Some(c) != commits[0].as_ref())
            || (in_form && known_commits.is_empty())
        {
            bail!(
                "Git ref {reference:?} reads as an abbreviated commit id, and is the name of {} too: {HOW}",
                all(&found)
            );
        }
    }
    // For the reflog: of refs at one commit, the branch has one.
    let branch = found.iter().position(|r| !r.name.starts_with("refs/tags/"));
    Ok(Some(found.swap_remove(branch.unwrap_or(0))))
}

/// The ref that a branch follows (`main@{upstream}`), by its full name: git
/// itself would shorten it, and then read the short name as any other.
fn followed(root: &Path, name: &str, head: bool, what: &str, reference: &str) -> Result<String> {
    let branch = if head {
        git(root, &["symbolic-ref", "--quiet", "HEAD"])?
    } else {
        Some(format!("refs/heads/{name}"))
    };
    let format = format!("--format=%(refname) {what}");
    let listed = match &branch {
        Some(b) => git(root, &["for-each-ref", &format, b])?,
        None => None,
    };
    listed
        .iter()
        .flat_map(|l| l.lines())
        .filter_map(|l| l.split_once(' '))
        .find(|(b, to)| Some(*b) == branch.as_deref() && !to.is_empty())
        .map(|(_, to)| to.to_string())
        .with_context(|| {
            format!("Git ref {reference:?}: no branch is checked out or named that follows another")
        })
}

/// Those of the refs with these full names that there are, in their order.
fn refs_named(root: &Path, names: &[String]) -> Result<Vec<Ref>> {
    let mut args = vec!["for-each-ref", "--format=%(objectname) %(refname)"];
    args.extend(names.iter().map(String::as_str));
    let listed = git(root, &args)?.context("git could not list the refs of this repository")?;
    // A pattern also matches what lies below it.
    let mut found: Vec<(usize, Ref)> = listed
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(object, name)| {
            let at = names.iter().position(|n| n == name)?;
            let (name, object) = (name.to_string(), object.to_string());
            Some((at, Ref { name, object }))
        })
        .collect();
    found.sort_by_key(|(at, _)| *at);
    Ok(found.into_iter().map(|(_, r)| r).collect())
}

/// The remotes of the repository. `origin` is one even where a job fetched
/// from an address and gave it no name.
fn remotes(root: &Path) -> Result<Vec<String>> {
    let listed = git(root, &["remote"])?.unwrap_or_default();
    let mut out: Vec<String> = listed.lines().map(str::to_string).collect();
    if !out.iter().any(|r| r == "origin") {
        out.push("origin".to_string());
    }
    Ok(out)
}

fn is_full_id(name: &str) -> bool {
    matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The abbreviated id in `name`, alone or at the end of what `git describe`
/// prints; and whether the name can hardly be anything else. `20261223` and
/// `facade` are names that people give.
fn abbreviated(name: &str) -> Option<(&str, bool)> {
    let is_id = |s: &str| s.len() >= 4 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if is_id(name) {
        let mixed = name.bytes().any(|b| b.is_ascii_digit())
            && name.bytes().any(|b| b.is_ascii_alphabetic());
        return Some((name, name.len() >= 7 && mixed));
    }
    let (before, id) = name.rsplit_once("-g")?;
    let counted = before
        .rsplit_once('-')
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    is_id(id).then_some((id, counted && id.len() >= 7))
}

/// The commit that git finds for `spec`.
fn ask(root: &Path, spec: &str) -> Result<Option<String>> {
    let spec = format!("{spec}^{{commit}}");
    let args = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &spec,
    ];
    let Some(id) = git(root, &args)?.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Unexpected output resolving git ref {spec:?}");
    }
    Ok(Some(id))
}

/// What git prints, or `None` if it fails.
fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let o = hardened_git(root)
        .args(args)
        .output()
        .with_context(|| format!("Failed to invoke `git {}`", args.join(" ")))?;
    let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
    Ok(o.status.success().then_some(text))
}
