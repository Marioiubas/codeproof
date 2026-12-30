//! Remediation re-evaluation: does a fresh gate decision show that a fix
//! for a blocked change, or for an incident, is acceptable?
//!
//! A remediation is often proposed by the same automation whose change was
//! blocked. Its claim "the fix passes" is only worth something when the
//! evidence was produced the same way as before and was not approved by the
//! proposer itself. Given the original decision and the fresh one, this
//! checks that:
//!
//! - both records are intact and signed by the trusted gate key;
//! - the original did not accept (there was something to remediate);
//! - the fresh decision is newer than the original;
//! - it was made under the same policy bytes (same digest) and the same
//!   organisation and team layers (name, digest, serial, signing key), so
//!   the bar was not lowered to let the fix through;
//! - it covers the same subjects;
//! - it measured the change against the same base, so that it saw all of it;
//! - it accepts;
//! - neither its gate signature nor any protected-path approval in it was
//!   made with a key belonging to the proposer.
//!
//! A decision made before v0.13 does not record the approver's key id; if
//! such a decision used an approval, independence cannot be shown and the
//! check is inconclusive.
//!
//! A pair of decisions neither of which was strict passes here: the default
//! gate makes them so. The report says whether the fresh one was strict and
//! what it warned of, and a strict gate takes only a report that says yes.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, Integrity, SourceRef, Subject, SubjectKind,
};
use crate::accept::gate::{Decision, Outcome};
use crate::accept::keys::{public_key_id, public_key_ids};
use crate::accept::policy::RuleOutcome;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The attribute of the check `remediation.outcome` with the commit that the
/// fresh decision judged (1.0.0-rc.10).
pub(super) const JUDGED_COMMIT: &str = "judged_commit";

/// The attribute of the same check that says whether the fresh decision was
/// strict (1.0.0-rc.12).
const FRESH_STRICT: &str = "fresh_strict";

/// The attribute of the same check that says whether the fresh decision held
/// evidence about code (1.0.0-rc.13). It is not there if that is not known.
const JUDGED_CODE: &str = "judged_code";

/// What the fresh decision of a remediation judged, as the report says it.
///
/// The rule: a remediation that rests on a decision about code belongs to the
/// commit that was judged, whatever its subject is. A decision has the
/// subjects of all of its reports in the order in which they were given, and
/// only the first of them was looked at (1.0.0-rc.12 audit).
pub(super) struct Judged {
    pub commit: Option<String>,
    /// `None` when the report does not say.
    pub code: Option<bool>,
}

/// `None` if `report` is no remediation report.
pub(super) fn judged_by(report: &AcceptanceReport) -> Option<Judged> {
    let outcome = report
        .checks
        .iter()
        .find(|c| c.id == "remediation.outcome")?;
    let said = outcome.attributes.get(JUDGED_CODE);
    let commit = outcome.attributes.get(JUDGED_COMMIT);
    let commit = commit.map(|c| c.trim().to_ascii_lowercase());
    Some(Judged {
        commit: commit.filter(|c| super::gate::is_commit_id(c)),
        code: match about_code(&report.subject) {
            true => Some(true),
            false => said.map(|c| c != "false"),
        },
    })
}

/// Whether a subject alone says that it is code of one commit.
fn about_code(s: &Subject) -> bool {
    let commit = s.version.as_deref().is_some_and(super::gate::is_commit_id);
    s.kind == SubjectKind::Software || (s.kind == SubjectKind::Infrastructure && commit)
}

/// How many warnings of the fresh decision are repeated.
const MAX_WARNINGS: usize = 10;

/// Why a strict gate does not take `report` for a remediation: whatever the
/// fresh gate only warned of (unsigned evidence, a policy that is not pinned)
/// was not shown, and a strict gate never sees that evidence itself.
pub(super) fn not_strict(report: &AcceptanceReport) -> Option<String> {
    let mut checks = report.checks.iter();
    checks.find(|c| c.id.starts_with("remediation."))?;
    let outcome = report.checks.iter().find(|c| c.id == "remediation.outcome");
    match outcome.and_then(|c| c.attributes.get(FRESH_STRICT)).map(String::as_str) {
        Some("true") => None,
        Some(_) => Some("the fresh decision of a remediation was not strict: gate the fix with `gate --strict`, and run `codeproof remediation` again with that decision".into()),
        None => Some("a remediation report does not say whether its fresh decision was strict: run `codeproof remediation` again".into()),
    }
}

pub struct RemediationInput<'a> {
    pub original: &'a Decision,
    pub original_path: &'a Path,
    pub fresh: &'a Decision,
    pub fresh_path: &'a Path,
    /// Public key the gate signs decisions with.
    pub gate_key: &'a Path,
    /// Public keys of whoever proposed the fix.
    pub proposer_keys: &'a [std::path::PathBuf],
}

/// Whether a base names the same place in every run, as a branch or a tag
/// does: `HEAD~1` and `fix~1` are counted from what goes on.
fn is_fixed_name(base: &str) -> bool {
    let moves = ["", "@", "HEAD", "FETCH_HEAD", "ORIG_HEAD", "MERGE_HEAD"];
    !moves.contains(&base) && !base.contains(['~', '^', ':']) && !base.contains("@{")
}

/// The commits whose changes `d` judged.
fn judged(d: &Decision) -> Vec<String> {
    let software = d
        .subjects
        .iter()
        .filter(|s| s.kind == SubjectKind::Software);
    let versions = software.filter_map(|s| s.version.clone());
    // From before the decision recorded it.
    let named = versions.filter(|v| super::gate::is_commit_id(v));
    match &d.protection.changed_paths_head {
        Some(head) => vec![head.clone()],
        None => named.collect(),
    }
}

/// `Err` with why a fresh decision that compared with commit `is` may not
/// have seen all of the change that commits `judged` hold over `was`. When
/// none of them is in the clone, `parents` are looked at, those of the merge
/// that was judged.
///
/// Whatever the base was called: a branch such as `origin/main` goes on, and
/// so does the id that CI passes for it, while `fix~1` and `origin/fix` go on
/// with the change itself (1.0.0-rc.7 review). A base that comes after the
/// old one, and has nothing of the change, hides nothing of it.
fn base_went_on(
    repo: &Path,
    was: &str,
    is: &str,
    judged: &[String],
    parents: &[String],
) -> Result<(), String> {
    let git = |args: &[&str]| crate::git::hardened_git(repo).args(args).output();
    let has = |id: &str| crate::git::resolve_commit(repo, id).is_ok();
    let ancestor = |a: &str, b: &str| match git(&["merge-base", "--is-ancestor", a, b]) {
        Ok(o) if o.status.success() => Ok(true),
        Ok(o) if o.status.code() == Some(1) => Ok(false),
        _ => Err(format!("git cannot compare {a} with {b}")),
    };
    let whole = git(&["rev-parse", "--is-shallow-repository"])
        .is_ok_and(|o| o.status.success() && o.stdout.trim_ascii() == b"false");
    if !whole || !has(was) || !has(is) {
        return Err(format!(
            "whether the new base has some of the change in it cannot be seen in {}: pass --repo with a clone that has both commits and the history before them (`fetch-depth: 0`)",
            repo.display()
        ));
    }
    if !ancestor(was, is)? {
        return Err("the new base does not come after the old one".into());
    }
    if judged.is_empty() {
        return Err("the original decision does not record which commit it judged".into());
    }
    let mut known: Vec<&String> = judged.iter().filter(|c| has(c)).collect();
    // In a pull request GitHub checks out a merge that it made for that run
    // and that no later clone has: what it merged stands for it. All of it
    // but what the old base has, which is no part of the change
    // (1.0.0-rc.7 review).
    if known.is_empty() && parents.iter().all(|p| has(p)) {
        for parent in parents {
            if !ancestor(parent, was)? {
                known.push(parent);
            }
        }
    }
    if known.is_empty() {
        return Err(format!(
            "{} has no commit of the change that the original decision judged ({}), as after a rebase, so whether the new base has some of it cannot be seen",
            repo.display(),
            judged.join(", ")
        ));
    }
    for commit in known {
        if ancestor(commit, is)? {
            return Err(format!(
                "the new base contains {commit}, which the original decision judged"
            ));
        }
        let shared = git(&["merge-base", "--all", commit, is]).ok();
        let shared = shared.filter(|o| matches!(o.status.code(), Some(0 | 1)));
        let Some(shared) = shared else {
            return Err(format!("git cannot compare {commit} with {is}"));
        };
        for at in String::from_utf8_lossy(&shared.stdout).split_whitespace() {
            if !ancestor(at, was)? {
                return Err(format!(
                    "the new base contains {at}, a part of the change that the original decision judged"
                ));
            }
        }
    }
    Ok(())
}

/// Compares what the change was measured against in both decisions: `Err`
/// with why the fresh one may have seen less of it, or `Ok` with a note.
///
/// `gate --diff HEAD` finds no change at all in what is committed, so that
/// a protected change nobody approved was in no fresh decision
/// (1.0.0-rc.6 audit).
fn same_base(o: &Decision, f: &Decision, repo: Option<&Path>) -> Result<Option<String>, String> {
    let of = |d: &Decision| {
        let from = d.protection.changed_paths_from.clone();
        let name = from.and_then(|f| f.strip_prefix("diff:").map(|b| b.trim().to_string()));
        name.map(|n| (n, d.protection.changed_paths_base.clone()))
    };
    // Lists are judged by where they come from, not here.
    let (Some((was, was_at)), Some((is, is_at))) = (of(o), of(f)) else {
        return Ok(None);
    };
    if was_at.is_some() && was_at == is_at {
        return Ok(None);
    }
    let again = format!(
        "run the gate with --diff {}",
        was_at.as_deref().unwrap_or(&was)
    );
    if let Some(base) = &is_at
        && judged(f).iter().any(|v| v.eq_ignore_ascii_case(base))
    {
        return Err(format!(
            "the fresh decision compared the change with `{is}`, which is the commit it judged, so it saw nothing that is committed: {again}"
        ));
    }
    let at = |c: &Option<String>| c.clone().unwrap_or_else(|| "not recorded".into());
    let both = format!("`{was}` ({}) and `{is}` ({})", at(&was_at), at(&is_at));
    let different = format!("the decisions compared the change with different bases, {both}");
    if let (Some(was), Some(is)) = (&was_at, &is_at) {
        let went_on = match repo {
            Some(repo) => base_went_on(
                repo,
                was,
                is,
                &judged(o),
                &o.protection.changed_paths_parents,
            ),
            None => Err("no repository was given to compare them in".into()),
        };
        return match went_on {
            Ok(()) => Ok(Some(format!("the base of the change has moved: {both}"))),
            Err(why) => Err(format!("{different}, and {why}. Or {again}")),
        };
    }
    // Decisions from before 1.0.0-rc.7 have the name only.
    if was != is {
        return Err(format!(
            "{different}, so the fresh one may not have seen all of it: {again}"
        ));
    }
    Ok((!is_fixed_name(&is)).then(|| {
        format!(
            "both decisions compared the change with `{is}`, but not both record which commit that was: gate again with this version"
        )
    }))
}

/// The checks an unmet rule of `o` judged that the same rule of `f` judged
/// less often, by id. An id is counted, not only looked up: every
/// verification report has a `tests.suite`, so the one of a report that was
/// left out is missed only by number.
fn not_judged_again(o: &Decision, f: &Decision) -> BTreeSet<String> {
    let count = |ids: &[String], id: &str| ids.iter().filter(|c| *c == id).count();
    let family = |id: &str| id.split('.').next().unwrap_or(id).to_string();
    let again: BTreeSet<String> = f
        .rules
        .iter()
        .flat_map(|r| r.matched_checks.iter().map(|c| family(c)))
        .collect();
    // Distinct inputs per kind: a scan that was not run again leaves fewer.
    let inputs = |d: &Decision, kind: &str| -> usize {
        d.sources
            .iter()
            .filter(|s| s.kind == kind)
            .map(|s| s.digest.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    };
    let inputs_kept = o
        .sources
        .iter()
        .all(|s| inputs(f, &s.kind) >= inputs(o, &s.kind));
    // Checks named after what they found, or after the resource they are
    // about, are meant to go away with it. Only when the same kind of
    // evidence was judged again, though: otherwise nobody looked.
    let named_after_item = |id: &str| {
        id.contains(".finding.")
            || ["terraform.ingress.", "k8s."]
                .iter()
                .any(|p| id.starts_with(p))
    };
    let mut unseen = BTreeSet::new();
    for r in o
        .rules
        .iter()
        .filter(|r| r.outcome != RuleOutcome::Satisfied)
    {
        let fresh: &[String] = f
            .rules
            .iter()
            .find(|x| x.rule == r.rule)
            .map_or(&[], |x| &x.matched_checks);
        for id in &r.matched_checks {
            let now = count(fresh, id);
            let resolved =
                now == 0 && named_after_item(id) && inputs_kept && again.contains(&family(id));
            if now < count(&r.matched_checks, id) && !resolved {
                unseen.insert(id.clone());
            }
        }
    }
    unseen
}

/// Why it cannot be seen that every report was made again, when several of
/// the original's say the same of the same subject: a second run for
/// staging then counts as the one for production (1.0.0-rc.5 audit). Only
/// the names of their files tell such reports apart, so each of the
/// original's needs a fresh one that is named after it.
fn same_name_not_shown(o: &Decision, f: &Decision) -> Option<String> {
    let twice = |ids: &[String]| ids.iter().collect::<BTreeSet<_>>().len() < ids.len();
    let mut unmet = o
        .rules
        .iter()
        .filter(|r| r.outcome != RuleOutcome::Satisfied);
    if !unmet.any(|r| twice(&r.matched_checks)) {
        return None;
    }
    let about = |s: &Subject| (s.kind.label(), s.name.clone());
    let mut seen = BTreeSet::new();
    let shared: BTreeSet<_> = o
        .subjects
        .iter()
        .map(about)
        .filter(|s| !seen.insert(s.clone()))
        .collect();
    for subject in shared {
        // An older decision lists no reports.
        let files = |d: &Decision| -> Vec<String> {
            let of_subject = d.subjects.iter().zip(&d.evidence);
            of_subject
                .filter(|(s, _)| about(s) == subject)
                .map(|(_, e)| e.path.clone())
                .collect()
        };
        let (before, after) = (files(o), files(f));
        if before.is_empty() || !each_named_again(&before, &after) {
            return Some(format!(
                "several reports of the original decision are about {:?} and hold the same checks, and the names of the fresh reports do not show that each was made again: give each its own subject name, or keep the names of the files",
                subject.1
            ));
        }
    }
    None
}

fn words(path: &str) -> Vec<String> {
    path.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether each of `before` has one of `after` that is named after it. A
/// report's own words are those no other of `before` has; a fresh file is
/// named after the only one whose words it has. Such a word may have a number
/// added (`windows2.json` for `windows.json`), but `shard12` is not a second
/// `shard1`. A word that every fresh file has, such as the directory they are
/// in, names none of them (1.0.0-rc.6 review).
fn each_named_again(before: &[String], after: &[String]) -> bool {
    let of = |paths: &[String]| paths.iter().map(|p| words(p)).collect::<Vec<_>>();
    let (paths, before, after) = (before, of(before), of(after));
    // By word, which report it belongs to; None if to several.
    let mut owner: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    for (i, file) in before.iter().enumerate() {
        for w in file {
            let of = owner.entry(w).or_insert(Some(i));
            *of = of.filter(|o| *o == i);
        }
    }
    // How often every fresh file has a word: `prod/prod.json` beside
    // `prod/staging.json` keeps one `prod`.
    let count = |file: &[String]| {
        let mut n: BTreeMap<String, usize> = BTreeMap::new();
        for w in file {
            *n.entry(w.clone()).or_default() += 1;
        }
        n
    };
    let counts: Vec<_> = after.iter().map(|f| count(f)).collect();
    let mut shared = counts.first().cloned().unwrap_or_default();
    for n in &counts {
        shared.retain(|w, k| {
            *k = (*k).min(n.get(w).copied().unwrap_or(0));
            *k > 0
        });
    }
    let owner_of = |word: &str| {
        owner.get(word).copied().unwrap_or_else(|| {
            let stem = word.trim_end_matches(|c: char| c.is_ascii_digit());
            owner.get(stem).copied().flatten()
        })
    };
    let mut again = vec![false; before.len()];
    let mut unnamed = Vec::new();
    for n in &counts {
        let left = n.iter().filter(|(w, k)| shared.get(*w) != Some(*k));
        let named: BTreeSet<usize> = left.filter_map(|(w, _)| owner_of(w)).collect();
        match named.len() {
            0 => unnamed.push(n),
            1 => named.iter().for_each(|i| again[*i] = true),
            // It could be either.
            _ => {}
        }
    }
    // One of `before` may have no word of its own (`report.json` beside
    // `report-prod.json`): a fresh file with its words and nobody's is it.
    let own: BTreeSet<usize> = owner.values().flatten().copied().collect();
    let mut plain = (0..before.len()).filter(|i| !own.contains(i));
    if let Some(i) = plain.next() {
        let name = words(paths[i].rsplit(['/', '\\']).next().unwrap_or_default());
        let is = |n: &&BTreeMap<String, usize>| name.iter().all(|w| n.contains_key(w));
        again[i] = plain.next().is_none() && unnamed.iter().any(is);
    }
    again.iter().all(|a| *a)
}

fn check(id: &str, title: &str) -> Check {
    Check::new(format!("remediation.{id}"), title, EvidenceKind::Static)
}

fn pass_or_fail(c: Check, ok: bool, why: impl Into<String>) -> Check {
    if ok {
        c.verdict(CheckVerdict::Pass)
    } else {
        c.verdict(CheckVerdict::Fail).reason(why)
    }
}

pub fn reevaluate(input: &RemediationInput) -> Result<AcceptanceReport> {
    reevaluate_in(input, None)
}

/// [`reevaluate`], with the repository of the change: only there can it be
/// seen whether a base that has moved hides some of the change.
pub fn reevaluate_in(input: &RemediationInput, repo: Option<&Path>) -> Result<AcceptanceReport> {
    let (o, f) = (input.original, input.fresh);
    let proposer: BTreeSet<String> = input
        .proposer_keys
        .iter()
        .map(|p| public_key_ids(p))
        .collect::<Result<Vec<_>>>()?
        .concat()
        .into_iter()
        .collect();
    let gate_id = public_key_id(input.gate_key)?;
    let mut checks = Vec::new();

    let o_ok = o.verify(Some(input.gate_key))?;
    let f_ok = f.verify(Some(input.gate_key))?;
    checks.push(
        pass_or_fail(
            check(
                "integrity",
                "Both decisions are intact and signed by the gate key",
            ),
            o_ok && f_ok,
            match (o_ok, f_ok) {
                (false, false) => "neither decision verifies against the gate key",
                (false, true) => "the original decision does not verify against the gate key",
                _ => "the fresh decision does not verify against the gate key",
            },
        )
        .attr("gate_key_id", gate_id.clone()),
    );

    let c = check(
        "original_not_accepted",
        "The original decision did not accept",
    )
    .attr("original_outcome", o.outcome.label());
    checks.push(if o.outcome == Outcome::Accept {
        c.verdict(CheckVerdict::Inconclusive)
            .reason("the original decision accepted; there is nothing this remediation fixes")
    } else {
        c.verdict(CheckVerdict::Pass)
    });

    checks.push(pass_or_fail(
        check("newer", "The fresh decision was made after the original"),
        f.decided_at > o.decided_at,
        format!(
            "the fresh decision ({}) is not newer than the original ({}); an old ACCEPT cannot stand in for a re-run",
            f.decided_at, o.decided_at
        ),
    ));

    // The repository layer's digest alone is not the bar: organisation and
    // team layers merged under it count too. A fresh decision that dropped,
    // added, reordered or swapped a layer (or its serial or signing key) was
    // judged by a different policy.
    let layers = |d: &Decision| -> Vec<(String, String, Option<u64>, String)> {
        d.policy
            .layers
            .iter()
            .map(|l| (l.name.clone(), l.digest.clone(), l.serial, l.key_id.clone()))
            .collect()
    };
    let show_layers = |d: &Decision| -> String {
        if d.policy.layers.is_empty() {
            "no base layers".to_string()
        } else {
            d.policy
                .layers
                .iter()
                .map(|l| {
                    format!(
                        "{} {}{} key {}",
                        l.name,
                        l.digest,
                        l.serial.map(|s| format!(" serial {s}")).unwrap_or_default(),
                        l.key_id
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let same_digest = f.policy.digest == o.policy.digest;
    let same_layers = layers(f) == layers(o);
    let mut why = Vec::new();
    if !same_digest {
        why.push(format!(
            "the policy changed: {} {} ({}) → {} {} ({})",
            o.policy.name,
            o.policy.version,
            o.policy.digest,
            f.policy.name,
            f.policy.version,
            f.policy.digest
        ));
    }
    if !same_layers {
        why.push(format!(
            "the policy layers changed: [{}] → [{}]",
            show_layers(o),
            show_layers(f)
        ));
    }
    checks.push(
        pass_or_fail(
            check(
                "same_policy",
                "The fresh decision used the same policy bytes and layers",
            ),
            same_digest && same_layers,
            why.join("; "),
        )
        .attr("policy_digest", f.policy.digest.clone()),
    );

    let names = |d: &Decision| -> BTreeSet<(String, String)> {
        d.subjects
            .iter()
            .map(|s| (s.kind.label().to_string(), s.name.clone()))
            .collect()
    };
    let missing: Vec<String> = names(o)
        .difference(&names(f))
        .map(|(k, n)| format!("{k} {n}"))
        .collect();
    checks.push(pass_or_fail(
        check(
            "same_subjects",
            "The fresh decision covers the original subjects",
        ),
        missing.is_empty(),
        format!("not evaluated again: {}", missing.join(", ")),
    ));

    // The fresh decision must have been made at least as strictly: a fix
    // re-gated without the protected-path check or the policy pin could
    // have edited golden data or the gate itself unseen.
    let mut c = check(
        "protection_as_strict",
        "The fresh decision checked protection at least as strictly",
    );
    let mut weaker = Vec::new();
    let mut unchecked = Vec::new();
    for (what, orig, fresh) in [
        (
            "changed paths were checked against [protect]",
            o.protection.changed_paths_checked,
            f.protection.changed_paths_checked,
        ),
        (
            "the policy digest was pinned",
            o.protection.policy_digest_pinned,
            f.protection.policy_digest_pinned,
        ),
    ] {
        match (orig, fresh) {
            (true, false) => {
                weaker.push(format!("the original decision {what}, the fresh one not"))
            }
            (false, false) => unchecked.push(format!("in neither decision {what}")),
            _ => {}
        }
    }
    if o.protection.strict && !f.protection.strict {
        weaker.push("the original decision was strict, the fresh one not".into());
    }
    // A list of changed paths is a claim by whoever ran the gate; only a
    // diff the gate computed from git shows what the change touched.
    let from_git = |d: &Decision| {
        d.protection
            .changed_paths_from
            .as_deref()
            .is_some_and(|f| f.starts_with("diff:"))
    };
    if f.protection.changed_paths_checked && !from_git(f) {
        if from_git(o) {
            weaker.push(
                "the original decision computed the changed paths from git, the fresh one took a supplied list".into(),
            );
        } else {
            unchecked.push(
                "the fresh decision's changed paths were a supplied list, not computed from git"
                    .into(),
            );
        }
    }
    let mut note = None;
    match same_base(o, f, repo) {
        Ok(n) => note = n,
        Err(why) => unchecked.push(why),
    }
    c = if !weaker.is_empty() {
        c.verdict(CheckVerdict::Fail)
    } else if !unchecked.is_empty() {
        c.verdict(CheckVerdict::Inconclusive)
    } else {
        c.verdict(CheckVerdict::Pass)
    };
    for r in weaker.into_iter().chain(unchecked).chain(note) {
        c = c.reason(r);
    }
    checks.push(c);

    // Re-gating the same evidence is not a fix.
    let versions = |d: &Decision| -> BTreeSet<(String, Option<String>, Option<String>)> {
        d.subjects
            .iter()
            .map(|s| (s.name.clone(), s.version.clone(), s.digest.clone()))
            .collect()
    };
    let digests =
        |d: &Decision| -> BTreeSet<String> { d.sources.iter().map(|s| s.digest.clone()).collect() };
    let same_subject = versions(o) == versions(f);
    let same_sources = digests(o) == digests(f);
    // The reports each decision judged. `sources` also lists what the
    // reports were made from, so it is read only when an older decision
    // records nothing better.
    let both_list_reports = !o.evidence.is_empty() && !f.evidence.is_empty();
    let judged = |d: &Decision| -> BTreeSet<String> {
        if both_list_reports {
            d.evidence.iter().map(|e| e.digest.clone()).collect()
        } else {
            digests(d)
        }
    };
    let (before, after) = (judged(o), judged(f));
    // Leaving a report out changes the set without adding any evidence:
    // that is how a failing check disappears (1.0.0-rc.2 audit). The same
    // report given twice is one report.
    let nothing_new = !after.is_empty() && after.is_subset(&before);
    let fewer = after.len() < before.len();
    let mut why = Vec::new();
    if same_subject && same_sources {
        why.push("the fresh decision judged the same subject version and the same evidence bytes as the original".to_string());
    } else if nothing_new {
        why.push(
            "every report the fresh decision judged was already in the original; none is new"
                .to_string(),
        );
    }
    if fewer {
        why.push(format!(
            "the fresh decision judged {} different report(s), the original {}: evidence was left out",
            after.len(),
            before.len()
        ));
    }
    let mut c = pass_or_fail(
        check(
            "evidence_changed",
            "The fresh decision judged new evidence, and all of the original's checks",
        ),
        why.is_empty(),
        why.join("; "),
    )
    .measure("original_sources", digests(o).len() as f64)
    .measure("fresh_sources", digests(f).len() as f64);
    let unseen = not_judged_again(o, f);
    if !unseen.is_empty() {
        if c.verdict == CheckVerdict::Pass {
            c = c.verdict(CheckVerdict::Inconclusive);
        }
        c = c.reason(format!(
            "under a rule the original did not satisfy, the fresh decision judged fewer of these check(s): {}",
            unseen
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(why) = same_name_not_shown(o, f) {
        if c.verdict == CheckVerdict::Pass {
            c = c.verdict(CheckVerdict::Inconclusive);
        }
        c = c.reason(why);
    }
    checks.push(c);

    let mut c =
        check("outcome", "The fresh decision accepts").attr("fresh_outcome", f.outcome.label());
    c = c.attr(FRESH_STRICT, f.protection.strict.to_string());
    // Whoever gates this report does not see what that gate warned of.
    let shown = f.warnings.iter().take(MAX_WARNINGS).cloned();
    let more = f.warnings.len().saturating_sub(MAX_WARNINGS);
    for w in shown.chain((more > 0).then(|| format!("{more} more warning(s)"))) {
        let mark = crate::limitations::MARK;
        c = c.reason(format!("{mark}the fresh decision warned: {w}"));
    }
    // An export of this report is about that commit.
    if let Some(head) = &f.protection.changed_paths_head {
        c = c.attr(JUDGED_COMMIT, head.clone());
    }
    // Infrastructure without a commit may be a cluster or files. A strict gate
    // does not accept files that name no commit. And a remediation that was
    // judged may rest on code that its subject does not name.
    let infra = |s: &Subject| s.kind == SubjectKind::Infrastructure;
    let mut matched = f.rules.iter().flat_map(|r| &r.matched_checks);
    let nested = matched.any(|c| c.starts_with("remediation."));
    if f.subjects.iter().any(about_code) {
        c = c.attr(JUDGED_CODE, "true");
    } else if !nested && (f.protection.strict || !f.subjects.iter().any(infra)) {
        c = c.attr(JUDGED_CODE, "false");
    }
    // What was judged is in no commit, least of all in the one named above.
    let uncommitted = f.evidence.iter().find(|e| e.uncommitted);
    checks.push(match (f.outcome, uncommitted) {
        (Outcome::Accept, Some(e)) => c.verdict(CheckVerdict::Inconclusive).reason(format!(
            "{} was made with uncommitted changes, so no commit holds the fix that was judged: commit it, then verify and gate it again",
            e.path
        )),
        (Outcome::Accept, None) => c.verdict(CheckVerdict::Pass),
        (Outcome::Block, _) => c
            .verdict(CheckVerdict::Fail)
            .reason("the fix is still blocked"),
        (Outcome::Escalate, _) => c
            .verdict(CheckVerdict::Inconclusive)
            .reason("the fresh decision escalated to a person"),
    });

    let mut c = check(
        "independent",
        "Neither the gate signature nor an approval was made by the proposer",
    )
    .measure("proposer_keys", proposer.len() as f64);
    let mut bad = Vec::new();
    let mut unknown = Vec::new();
    if let Some(sig) = &f.signature
        && proposer.contains(&sig.key_id)
    {
        bad.push(format!(
            "the decision is signed by proposer key {}",
            sig.key_id
        ));
    }
    if gate_id.is_empty() || proposer.contains(&gate_id) {
        bad.push("the trusted gate key is one of the proposer's keys".to_string());
    }
    match (&f.protection.approved_by, &f.protection.approver_key_id) {
        (Some(_), Some(k)) if proposer.contains(k) => {
            bad.push(format!("protected changes were approved with proposer key {k}"))
        }
        (Some(by), Some(k)) => {
            c = c.attr("approver_key_id", k.clone()).attr("approved_by", by.clone());
        }
        (Some(by), None) => unknown.push(format!(
            "protected changes were approved by {by:?}, but the decision does not record the approver's key"
        )),
        (None, _) => {}
    }
    if proposer.is_empty() {
        unknown.push("no proposer key was given, so independence was not checked".to_string());
    }
    c = if !bad.is_empty() {
        c.verdict(CheckVerdict::Fail)
    } else if !unknown.is_empty() {
        c.verdict(CheckVerdict::Inconclusive)
    } else {
        c.verdict(CheckVerdict::Pass)
    };
    for r in bad.into_iter().chain(unknown) {
        c = c.reason(r);
    }
    // Whose key vouches for evidence is for the policy and whoever runs the
    // gate to say: a note, not a verdict.
    for e in &f.evidence {
        if e.integrity == Integrity::Signed
            && let Some(k) = e.key_id.as_ref().filter(|k| proposer.contains(*k))
        {
            c = c.reason(format!("note: {} is signed with proposer key {k}", e.path));
        }
    }
    checks.push(c);

    // The code, if there is any, and best what says of which commit it is.
    let rank = |s: &&Subject| {
        let commit = s.version.as_deref().is_some_and(super::gate::is_commit_id);
        (!about_code(s), s.kind != SubjectKind::Software, !commit)
    };
    let subject = f.subjects.iter().min_by_key(rank).cloned();
    let subject = subject.unwrap_or(Subject {
        kind: SubjectKind::Software,
        name: "remediation".into(),
        version: None,
        digest: None,
    });
    let mut report = AcceptanceReport::new(subject, checks);
    for (kind, path, d) in [
        ("original-decision", input.original_path, o),
        ("fresh-decision", input.fresh_path, f),
    ] {
        report.sources.push(SourceRef {
            kind: kind.into(),
            path: path.to_string_lossy().into_owned(),
            digest: d.decision_digest.clone(),
        });
    }
    report.limitations = vec![
        "Shows the fix was judged by the same policy and gate; it does not re-run the evidence".into(),
        "Key ids identify keys, not people: independence holds only if the proposer's keys are all listed".into(),
    ];
    report.refresh_verdict();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This took time in the cube of the number of reports: 800 half a
    /// minute.
    // @req(CP-74)
    #[test]
    fn the_names_of_many_reports_are_compared_in_time() {
        let files = |dir: &str, n: usize| -> Vec<String> {
            let path = |i| format!("{dir}/out/results/a{i}x.json");
            (0..n).rev().map(path).collect()
        };
        let before = files("run1", 20_000);
        assert!(each_named_again(&before, &files("run2", 20_000)));
        assert!(!each_named_again(&before, &files("run2", 19_999)));
    }
}
