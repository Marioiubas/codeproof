//! Fleet reports (v0.32): one view over many repositories' stored reports.
//!
//! `codeproof fleet report --repos repos.txt` reads a list of repositories,
//! one per line as `<name> <directory>` (blank lines and `#` comments are
//! skipped; a relative directory is relative to the list file). Every
//! `*.json` file (`.JSON` too) in a directory that loads as a verification or acceptance
//! report is one point in that repository's history, ordered by its
//! `generated_at`. Files that are not reports are counted and named, never
//! silently dropped, and so is a subdirectory (one level down, not read) with a
//! report that is not older than the latest.
//!
//! For each repository the report gives the latest verdict, the verdict
//! history (oldest first), the latest pass rate of checks, its change
//! since the previous report, and the latest report's integrity. The fleet
//! summary counts repositories by latest verdict; a repository with no
//! report is `inconclusive`, not missing.
//!
//! Which report is "latest" (0.34). A report's own `generated_at` is
//! whatever its writer put there, so a stale report can claim to be new.
//! With `--log`, only reports whose digest a logged decision cites are
//! anchored, and they are ordered by the log sequence of the first decision
//! that cites them. Without a log but with `--evidence-key`, reports whose
//! seal is signed by that key are anchored and ordered by their (signed)
//! `generated_at`. Unanchored reports stay in the history, before the
//! anchored ones, but never become latest, and trend and change leave them
//! out; a repository with no anchored report has no latest. With neither
//! option the order is the self-reported `generated_at`, as before, and
//! `latest_basis` says so.
//!
//! A log also tells what is missing: a report about a subject of the
//! directory, first cited after the latest one there or together with it, that
//! is not there. Of several, the last one decides, as it would be the latest.
//! If a decision that cites it did not accept, a latest pass counts as
//! `inconclusive`; if all did, there is a note, for the log does not have the
//! verdict of the report (1.0.0-rc.10). Older reports may be pruned, and a log may be
//! shared: those of other subjects say nothing here.
//!
//! Each point names the subject of its report. A directory whose reports of
//! one kind are about several is listed with them, and a latest pass that is
//! about what another repository of the list reports on counts as
//! `inconclusive`: it was filed in the wrong place.

use crate::accept::evidence::{
    AcceptanceReport, CheckVerdict, DigestOf, Integrity, Subject, SubjectKind, load_report_checked,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "codeproof-fleet/1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Point {
    pub generated_at: String,
    pub file: String,
    pub verdict: CheckVerdict,
    /// What the report is about, as it says itself (1.0.0-rc.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<Subject>,
    pub checks: usize,
    pub passed: usize,
    /// Passed checks over all checks, or none when there are no checks.
    pub pass_rate: Option<f64>,
    pub integrity: String,
    /// Canonical digest of the report (as decisions cite it).
    #[serde(default)]
    pub digest: String,
    /// What places this report in time (0.34): `log`, `signed` or
    /// `self-reported`.
    #[serde(default = "self_reported")]
    pub anchor: String,
    /// Sequence of the first logged decision citing this report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_seq: Option<u64>,
}

fn self_reported() -> String {
    "self-reported".into()
}

/// How reports are placed in time.
#[derive(Debug, Clone, Default)]
pub struct FleetOptions {
    /// A transparency log: reports are ordered by the decisions citing them.
    pub log: Option<PathBuf>,
    /// Public key evidence seals are signed with: signed reports are ordered
    /// by their signed time.
    pub evidence_key: Option<PathBuf>,
}

impl FleetOptions {
    fn basis(&self) -> &'static str {
        if self.log.is_some() {
            "log"
        } else if self.evidence_key.is_some() {
            "signed"
        } else {
            "self-reported"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RepoSummary {
    pub name: String,
    pub directory: String,
    pub latest: Option<Point>,
    /// Verdicts, oldest first.
    pub trend: Vec<CheckVerdict>,
    /// Latest pass rate minus the previous report's.
    pub pass_rate_change: Option<f64>,
    pub history: Vec<Point>,
    /// Files that are not reports, with why.
    // And reports that a decision did not accept, and that are not here
    // ([`name_missing`]). The text above is part of the published schema.
    pub skipped: Vec<String>,
    // What is missing and was accepted. Shown, and no part of the JSON, whose
    // schema is published.
    #[serde(skip)]
    pub notes: Vec<String>,
    /// What decided `latest` (0.34): `log`, `signed` or `self-reported`.
    #[serde(default = "self_reported")]
    pub latest_basis: String,
    /// Reports that could not be placed in time and so cannot be latest.
    #[serde(default)]
    pub unanchored: usize,
    /// The names, when reports of one kind are about more than one: a
    /// renamed project, several models, or a report of another repository
    /// (1.0.0-rc.7).
    #[serde(default)]
    pub other_subjects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FleetReport {
    pub schema: String,
    pub generated_at: String,
    pub repositories: Vec<RepoSummary>,
    /// Repositories by latest verdict (`pass`, `fail`, `inconclusive`,
    /// `info`). A latest pass beside files that could not be read counts as
    /// `inconclusive`: one of them may be newer. So does one about what
    /// another repository of the list is about ([`misfiled`]).
    pub summary: BTreeMap<String, usize>,
}

fn verdict_label(v: CheckVerdict) -> &'static str {
    match v {
        CheckVerdict::Pass => "pass",
        CheckVerdict::Fail => "fail",
        CheckVerdict::Inconclusive => "inconclusive",
        CheckVerdict::Info => "info",
    }
}

fn point(file: &Path, r: &AcceptanceReport, integrity: Integrity, digest: String) -> Point {
    let checks = r.checks.len();
    let passed = r
        .checks
        .iter()
        .filter(|c| c.verdict == CheckVerdict::Pass)
        .count();
    Point {
        generated_at: r.generated_at.to_string(),
        file: file.display().to_string(),
        verdict: r.verdict,
        subject: Some(r.subject.clone()),
        checks,
        passed,
        pass_rate: (checks > 0).then_some(passed as f64 / checks as f64),
        integrity: integrity.label().into(),
        digest,
        anchor: self_reported(),
        log_seq: None,
    }
}

/// Report digest → sequence of the first logged decision citing it. The
/// log's chain must verify: an anchor from a rewritten log is no anchor.
pub fn log_anchors(log: &Path) -> Result<HashMap<String, u64>> {
    let cited = cited_reports(log)?.into_iter();
    Ok(cited.map(|c| (c.digest, c.seq)).collect())
}

/// A report as the first logged decision that cites it does.
struct Cited {
    seq: u64,
    digest: String,
    path: String,
    /// Kind and name, unless the decision is too old to say.
    subject: Option<(&'static str, String)>,
    /// Whether every logged decision that cites it accepts.
    accepted: bool,
    /// Whether one that does not is about other reports too. It does not say
    /// which of them it was for: its reasons name checks, not reports.
    shared: bool,
}

/// Every report that a logged decision cites, once, in the order of the log.
fn cited_reports(log: &Path) -> Result<Vec<Cited>> {
    let v = crate::accept::translog::verify(log, None)?;
    if !v.valid {
        bail!(
            "the log {} does not verify ({}): it cannot order reports",
            log.display(),
            v.reason.unwrap_or_default()
        );
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Cited> = Vec::new();
    for e in crate::accept::translog::read(log)? {
        if e.kind != "decision" {
            continue;
        }
        let Ok(d) = crate::schemas::read_signed::<crate::accept::gate::Decision>(
            "decision",
            e.record.as_bytes(),
        ) else {
            continue;
        };
        for (n, ev) in d.evidence.iter().enumerate() {
            let accepted = d.outcome == super::gate::Outcome::Accept;
            let shared = !accepted && d.evidence.len() > 1;
            if let Some(at) = seen.get(&ev.digest) {
                out[*at].accepted &= accepted;
                out[*at].shared |= shared;
                continue;
            }
            seen.insert(ev.digest.clone(), out.len());
            let subject = d.subjects.get(n);
            out.push(Cited {
                seq: e.seq,
                digest: ev.digest.clone(),
                path: ev.path.clone(),
                subject: subject.map(|s| (s.kind.label(), s.name.clone())),
                accepted,
                shared,
            });
        }
    }
    Ok(out)
}

/// Parses `repos.txt`.
pub fn read_repo_list(path: &Path) -> Result<Vec<(String, PathBuf)>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, dir)) = line.split_once(char::is_whitespace) else {
            bail!(
                "{}:{}: expected `<name> <directory>`",
                path.display(),
                i + 1
            );
        };
        if !names.insert(name.to_string()) {
            bail!(
                "{}:{}: repository {name} is listed twice",
                path.display(),
                i + 1
            );
        }
        let dir = PathBuf::from(dir.trim());
        out.push((
            name.to_string(),
            if dir.is_absolute() {
                dir
            } else {
                base.join(dir)
            },
        ));
    }
    if out.is_empty() {
        bail!("{} lists no repositories", path.display());
    }
    Ok(out)
}

pub fn summarize_repo(name: &str, dir: &Path) -> Result<RepoSummary> {
    summarize_repo_with(name, dir, &FleetOptions::default(), None)
}

/// The `.json` files of a directory, in any case of letters, and its
/// subdirectories.
fn entries(dir: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let all = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path()));
    let (mut below, mut files): (Vec<_>, Vec<_>) = all.partition(|p| p.is_dir());
    files.retain(|p| {
        let end = p.extension();
        end.is_some_and(|x| x.eq_ignore_ascii_case("json")) && p.is_file()
    });
    files.sort();
    below.sort();
    Ok((files, below))
}

/// Digest of what a report says, and when: without its seal, and without the
/// files it was read from. One made with `evidence --from` names two, itself
/// and the report that it says the same as.
fn said(report: &AcceptanceReport) -> Option<String> {
    let mut bare = report.clone();
    bare.sources.retain(|s| s.digest_of() != DigestOf::Report);
    bare.content_digest().ok()
}

/// What to say of the subdirectories of `dir` that are not `listed` as
/// repositories themselves and have a report that is not older than the
/// latest here. Reading them in would change what is known as this history;
/// an archive of older ones hides nothing.
fn newer_below(dir: &Path, latest: Option<&Point>, listed: &[PathBuf]) -> Vec<String> {
    let last = latest.and_then(|p| p.generated_at.parse::<jiff::Timestamp>().ok());
    let (_, below) = entries(dir).unwrap_or_default();
    let named = |sub: &PathBuf| sub.canonicalize().is_ok_and(|s| listed.contains(&s));
    // The same report twice hides nothing: `latest.json` beside a history, or
    // `--output` beside `.codeproof/report.json`.
    let here = std::cell::OnceCell::new();
    let known = |r: &AcceptanceReport| {
        let here = here.get_or_init(|| {
            let (files, _) = entries(dir).unwrap_or_default();
            let all = files
                .iter()
                .filter_map(|f| load_report_checked(f, None).ok());
            all.filter_map(|(r, _)| said(&r)).collect::<Vec<_>>()
        });
        said(r).is_some_and(|r| here.contains(&r))
    };
    let newer = |f: &PathBuf| {
        load_report_checked(f, None)
            .is_ok_and(|(r, _)| last.is_none_or(|last| r.generated_at >= last) && !known(&r))
    };
    let found = below.into_iter().filter(|sub| !named(sub)).filter_map(|sub| {
        let (files, _) = entries(&sub).ok()?;
        let file = files.into_iter().find(newer)?;
        Some(format!(
            "{}: a report that is not older than the latest one here, in a subdirectory, which is not read: move it up, or list {} as a repository",
            file.display(),
            sub.display()
        ))
    });
    found.collect()
}

/// Like [`summarize_repo`], placing reports in time as `opts` says;
/// `anchors` is [`log_anchors`] of `opts.log`.
pub fn summarize_repo_with(
    name: &str,
    dir: &Path,
    opts: &FleetOptions,
    anchors: Option<&HashMap<String, u64>>,
) -> Result<RepoSummary> {
    let mut history = Vec::new();
    let mut skipped = Vec::new();
    let (files, _) = match entries(dir) {
        Ok(found) => found,
        Err(e) => {
            skipped.push(format!("{}: {e}", dir.display()));
            Default::default()
        }
    };
    let basis = opts.basis();
    for f in files {
        match load_report_checked(&f, opts.evidence_key.as_deref()) {
            Ok((r, i)) => {
                let mut p = point(&f, &r, i.integrity, i.digest.clone());
                match basis {
                    "log" => {
                        if let Some(seq) = anchors.and_then(|a| a.get(&i.digest)) {
                            p.anchor = "log".into();
                            p.log_seq = Some(*seq);
                        }
                    }
                    "signed" if i.integrity == Integrity::Signed => p.anchor = "signed".into(),
                    _ => {}
                }
                history.push((r.generated_at, p));
            }
            // What the gate itself writes next to the reports is no result.
            Err(e) => {
                if !is_gate_record(&f) {
                    skipped.push(format!("{}: {e:#}", f.display()));
                }
            }
        }
    }
    // Unanchored reports first (by their own claim), then anchored ones in
    // anchor order; ties by file name, so the order is total.
    let anchored = |p: &Point| basis == "self-reported" || p.anchor != "self-reported";
    // Reports cited by one logged decision share its sequence: they are
    // concurrent, and their own claimed times must not order them. The
    // worst verdict goes last, so a stale pass beside a failure cited by
    // the same decision is never the latest.
    let severity = |v: CheckVerdict| match v {
        CheckVerdict::Pass => 0,
        CheckVerdict::Info => 1,
        CheckVerdict::Inconclusive => 2,
        CheckVerdict::Fail => 3,
    };
    history.sort_by(|a, b| {
        let by_claim = if basis == "log" && anchored(&a.1) && anchored(&b.1) {
            severity(a.1.verdict).cmp(&severity(b.1.verdict))
        } else {
            a.0.cmp(&b.0)
        };
        anchored(&a.1)
            .cmp(&anchored(&b.1))
            .then_with(|| a.1.log_seq.cmp(&b.1.log_seq))
            .then(by_claim)
            .then_with(|| a.1.file.cmp(&b.1.file))
    });
    let history: Vec<Point> = history.into_iter().map(|(_, p)| p).collect();
    let other_subjects = several_subjects(&history);
    let unanchored = history.iter().filter(|p| !anchored(p)).count();
    let latest = history.last().filter(|p| anchored(p)).cloned();
    // Those that nothing places in time are no part of what became of the
    // others: a newer and worse one that was not gated made the latest look
    // like an improvement (1.0.0-rc.10 audit).
    let placed: Vec<&Point> = history.iter().filter(|p| anchored(p)).collect();
    let pass_rate_change = match placed[..] {
        [.., before, last] => last.pass_rate.zip(before.pass_rate).map(|(a, b)| a - b),
        _ => None,
    };
    Ok(RepoSummary {
        name: name.into(),
        directory: dir.display().to_string(),
        latest,
        trend: placed.iter().map(|p| p.verdict).collect(),
        pass_rate_change,
        history,
        skipped,
        notes: vec![],
        latest_basis: basis.into(),
        unanchored,
        other_subjects,
    })
}

type Named<'a> = (&'static str, &'a str);

fn named(p: &Point) -> Option<Named<'_>> {
    p.subject
        .as_ref()
        .map(|s| (s.kind.label(), s.name.as_str()))
}

/// The subjects of each kind that has more than one name in `history`.
fn several_subjects(history: &[Point]) -> Vec<String> {
    let mut by_kind: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (kind, name) in history.iter().filter_map(named) {
        by_kind.entry(kind).or_default().insert(name);
    }
    by_kind
        .iter()
        .filter(|(_, names)| names.len() > 1)
        .flat_map(|(kind, names)| names.iter().map(move |n| format!("{kind} {n}")))
        .collect()
}

/// For each repository, the one of the list whose report its latest result
/// seems to be. A report that was written or copied there stood for the
/// wrong repository, and nothing said so (1.0.0-rc.6 audit). It is one when
///
/// - the very same report is also in the other directory, unless all the
///   rest here is about its subject too, or only the other has reports about
///   something else, or neither has any other report, as when one directory
///   is listed under two names;
/// - all reports before it are about one other thing, and those of the other
///   directory about this one;
/// - the two are named after each other's subjects.
///
/// Several models or datasets in a directory are no sign of anything: a
/// registry has them. Neither is a third service in the directory of a
/// monorepo. A name in the list need not be the one in the reports.
fn misfiled(repositories: &[RepoSummary]) -> Vec<Option<String>> {
    let judged = |p: &&Point| {
        let kind = p.subject.as_ref().map(|s| s.kind);
        !matches!(kind, None | Some(SubjectKind::Model | SubjectKind::Dataset))
    };
    let mixed =
        |r: &RepoSummary, (kind, name): Named| r.other_subjects.contains(&format!("{kind} {name}"));
    // The one subject of a kind that came before the latest report.
    let home = |r: &'_ RepoSummary, kind: &str| -> Option<String> {
        let before = match r.history.len() {
            1 => &r.history[..],
            n => &r.history[..n.saturating_sub(1)],
        };
        let mut names = before.iter().filter_map(named).filter(|n| n.0 == kind);
        let (_, first) = names.next()?;
        names.all(|(_, n)| n == first).then(|| first.to_string())
    };
    let mut homes: HashMap<Named, usize> = HashMap::new();
    let mut by_name: HashMap<&str, &RepoSummary> = HashMap::new();
    // One report, and no other to tell by whose it is.
    let one = |r: &RepoSummary| r.history.iter().all(|p| p.digest == r.history[0].digest);
    let alone: Vec<bool> = repositories.iter().map(one).collect();
    // Directories about one subject first, and of those the ones that have
    // more than the report.
    let mut holders: HashMap<&str, Vec<usize>> = HashMap::new();
    for (several, single) in [(false, false), (false, true), (true, false)] {
        for (i, r) in repositories.iter().enumerate() {
            if alone[i] != single {
                continue;
            }
            let mut seen = BTreeSet::new();
            for p in r.history.iter().filter(judged) {
                let Some(of) = named(p) else { continue };
                if mixed(r, of) == several && !p.digest.is_empty() && seen.insert(&p.digest) {
                    holders.entry(&p.digest).or_default().push(i);
                }
            }
        }
    }
    for (i, r) in repositories.iter().enumerate() {
        by_name.insert(&r.name, r);
        let kinds: BTreeSet<Named> = r.history.iter().filter_map(named).collect();
        for of in kinds {
            if home(r, of.0).as_deref() == Some(of.1) {
                homes.insert(of, i);
            }
        }
    }
    let of = |i: usize, r: &RepoSummary| -> Option<String> {
        let latest = r.latest.as_ref().filter(judged)?;
        let subject = named(latest)?;
        // One about a single subject comes first, if there is any.
        let held = holders.get(latest.digest.as_str());
        let other = held.and_then(|h| h.iter().copied().find(|h| *h != i));
        if let Some((o, other)) = other.map(|h| (h, &repositories[h])) {
            let rest = |p: &Point| p.digest != latest.digest && named(p) == Some(subject);
            let own = r.history.iter().any(rest);
            let copy = !own && !mixed(other, subject) && !(alone[i] && alone[o]);
            if mixed(r, subject) || copy {
                return Some(other.name.clone());
            }
        }
        if home(r, subject.0).is_some_and(|h| h != subject.1)
            && let Some(other) = homes.get(&subject).filter(|o| **o != i)
        {
            return Some(repositories[*other].name.clone());
        }
        let other = by_name.get(subject.1).filter(|o| o.name != r.name)?;
        let crossed = named(other.latest.as_ref()?)? == (subject.0, r.name.as_str());
        crossed.then(|| other.name.clone())
    };
    repositories
        .iter()
        .enumerate()
        .map(|(i, r)| of(i, r))
        .collect()
}

/// Names for each repository the last logged report about a subject of its
/// anchored ones that is newer than its latest and not there. With the newest
/// report gone, the one before it was the latest, and nothing said so
/// (1.0.0-rc.9 audit).
///
/// Only that one counts: with every file there it would be the latest. If some
/// decision did not accept it, it goes into `skipped`, also when the decision
/// that cited the latest one cited it as well. If all accepted, it is a note:
/// gates for pull requests write to the same log, and so do others about
/// something of the same name. One that is only in a directory about several
/// subjects is missing too, for a later report of another one covers it there.
fn name_missing(repositories: &mut [RepoSummary], cited: &[Cited]) {
    // Which directories have a report, and whether one of them shows it.
    let mut held: HashMap<&str, (usize, bool)> = HashMap::new();
    let mut files: HashSet<PathBuf> = HashSet::new();
    for (i, r) in repositories.iter().enumerate() {
        for p in &r.history {
            let of = named(p).map(|(kind, name)| format!("{kind} {name}"));
            let shows = of.is_none_or(|of| !r.other_subjects.contains(&of));
            held.entry(&p.digest).or_insert((i, false)).1 |= shows;
            files.extend(std::path::absolute(&p.file));
        }
    }
    // The last one is enough, and keeps this linear in log and directories.
    // Of one decision, the one that another did not accept.
    let newer = |a: &Cited, b: &Cited| (a.seq, !a.accepted) >= (b.seq, !b.accepted);
    #[derive(Default)]
    struct Last<'a> {
        gone: Option<&'a Cited>,
        elsewhere: Option<(&'a Cited, usize)>,
    }
    let mut last: HashMap<Named, Last> = HashMap::new();
    for c in cited {
        let Some((kind, name)) = &c.subject else {
            continue;
        };
        let of = last.entry((*kind, name.as_str())).or_default();
        match held.get(c.digest.as_str()) {
            None if of.gone.is_none_or(|g| newer(c, g)) => of.gone = Some(c),
            Some((i, false)) if of.elsewhere.is_none_or(|(e, _)| newer(c, e)) => {
                of.elsewhere = Some((c, *i));
            }
            _ => {}
        }
    }
    let place = |c: &Cited, holder: Option<usize>| {
        let changed = std::path::absolute(&c.path).is_ok_and(|p| files.contains(&p));
        let what = match holder {
            Some(i) => format!(
                "is only in the directory of {}, among reports about something else",
                repositories[i].name
            ),
            None if changed => {
                "has other contents now: it was changed, sealed or written again since it was gated"
                    .into()
            }
            None => "is in no directory of the list".into(),
        };
        format!(
            "{}, cited by entry {} of the log, {what} ({})",
            c.path, c.seq, c.digest
        )
    };
    let mut found = Vec::new();
    for r in repositories.iter() {
        let (mut skipped, mut notes) = (Vec::new(), Vec::new());
        let anchored = r.history.iter().filter(|p| p.log_seq.is_some());
        let subjects: BTreeSet<Named> = anchored.filter_map(named).collect();
        let own: HashSet<&str> = r.history.iter().map(|p| p.digest.as_str()).collect();
        if let Some(latest) = r.latest.as_ref().and_then(|p| p.log_seq) {
            for of in subjects.iter().filter_map(|s| last.get(s)) {
                let elsewhere = of.elsewhere.filter(|(c, _)| !own.contains(&*c.digest));
                let (c, holder) = match (of.gone, elsewhere) {
                    (Some(g), Some((e, _))) if newer(g, e) => (g, None),
                    (_, Some((e, i))) => (e, Some(i)),
                    (Some(g), None) => (g, None),
                    (None, None) => continue,
                };
                if !c.accepted && c.seq >= latest {
                    let whose = if c.shared {
                        "A decision about it and other reports did not accept, and does not say for which"
                    } else {
                        "A decision about it did not accept"
                    };
                    skipped.push(format!(
                        "{}. {whose}, and it is not older than the latest one here: put it back, or run the gate again and keep its report",
                        place(c, holder)
                    ));
                } else if c.accepted && c.seq >= latest {
                    notes.push(format!(
                        "{}. The decision accepted; the verdict of the report itself is not in the log",
                        place(c, holder)
                    ));
                }
            }
        }
        found.push((skipped, notes));
    }
    for (r, (skipped, notes)) in repositories.iter_mut().zip(found) {
        r.skipped.extend(skipped);
        r.notes = notes;
    }
}

/// Whether `file` is a whole gate decision or approval, and so not a report
/// that could not be read.
fn is_gate_record(file: &Path) -> bool {
    let Ok(raw) = std::fs::read(file) else {
        return false;
    };
    crate::schemas::read_signed::<super::gate::Decision>("decision", &raw)
        .is_ok_and(|d| d.verify(None).unwrap_or(false))
        || crate::schemas::read_signed::<super::gate::Approval>("approval", &raw).is_ok()
}

pub fn fleet_report(list: &Path) -> Result<FleetReport> {
    fleet_report_with(list, &FleetOptions::default())
}

pub fn fleet_report_with(list: &Path, opts: &FleetOptions) -> Result<FleetReport> {
    let cited = match &opts.log {
        Some(log) => Some(cited_reports(log)?),
        None => None,
    };
    let anchors: Option<HashMap<String, u64>> = cited
        .as_ref()
        .map(|all| all.iter().map(|c| (c.digest.clone(), c.seq)).collect());
    let mut repositories = Vec::new();
    let mut summary: BTreeMap<String, usize> = BTreeMap::new();
    let list = read_repo_list(list)?;
    let listed: Vec<PathBuf> = list
        .iter()
        .filter_map(|l| l.1.canonicalize().ok())
        .collect();
    for (name, dir) in list {
        let mut s = summarize_repo_with(&name, &dir, opts, anchors.as_ref())?;
        s.skipped
            .extend(newer_below(&dir, s.latest.as_ref(), &listed));
        repositories.push(s);
    }
    name_missing(&mut repositories, cited.as_deref().unwrap_or_default());
    for (s, misfiled) in repositories.iter().zip(misfiled(&repositories)) {
        let v = s
            .latest
            .as_ref()
            .map_or(CheckVerdict::Inconclusive, |p| p.verdict);
        // A file that could not be read may be the newest report, so a
        // PASS before it is not known to be the latest.
        let unsure = !s.skipped.is_empty() || misfiled.is_some();
        let v = if v == CheckVerdict::Pass && unsure {
            CheckVerdict::Inconclusive
        } else {
            v
        };
        *summary.entry(verdict_label(v).into()).or_default() += 1;
    }
    Ok(FleetReport {
        schema: SCHEMA.into(),
        generated_at: jiff::Timestamp::now().to_string(),
        repositories,
        summary,
    })
}

/// The reports that nothing anchors and that state a later time than the
/// latest one does. Nobody can say whether they are, so they change nothing.
fn claims_newer(r: &RepoSummary) -> Option<String> {
    let time = |p: &Point| p.generated_at.parse::<jiff::Timestamp>().ok();
    let latest = r.latest.as_ref().filter(|p| p.anchor != self_reported())?;
    let later = |p: &&Point| p.anchor == self_reported() && time(p) > time(latest);
    let later: Vec<&Point> = r.history.iter().filter(later).collect();
    let last = later.last()?;
    let last = format!("{} ({})", last.file, last.generated_at);
    Some(match later.len() {
        1 => format!("{}: {last}", r.name),
        n => format!("{}: {n} reports, the last of them {last}", r.name),
    })
}

/// A Markdown table, one row per repository.
pub fn render_markdown(f: &FleetReport) -> String {
    let mark = |v: CheckVerdict| match v {
        CheckVerdict::Pass => "P",
        CheckVerdict::Fail => "F",
        CheckVerdict::Inconclusive => "?",
        CheckVerdict::Info => "i",
    };
    let mut s = String::from(
        "| Repository | Latest | Pass rate | Change | Integrity | Trend (oldest first) | Subject |\n|---|---|---|---|---|---|---|\n",
    );
    for r in &f.repositories {
        let (latest, rate, integrity) = match &r.latest {
            Some(p) => (
                verdict_label(p.verdict).to_uppercase(),
                p.pass_rate
                    .map_or("-".into(), |x| format!("{:.1}%", x * 100.0)),
                p.integrity.clone(),
            ),
            None if !r.history.is_empty() => ("NO ANCHORED REPORT".into(), "-".into(), "-".into()),
            None => ("NO REPORT".into(), "-".into(), "-".into()),
        };
        let latest = match r.skipped.len() {
            0 => latest,
            n => format!("{latest} ({n} file(s) not read)"),
        };
        let change = r
            .pass_rate_change
            .map_or("-".into(), |d| format!("{:+.1} pp", d * 100.0));
        let trend: String = r.trend.iter().map(|v| mark(*v)).collect();
        let trend = match (trend.is_empty(), r.unanchored) {
            (true, 0) => "-".into(),
            (true, n) => format!("- ({n} not anchored)"),
            (false, 0) => format!("`{trend}`"),
            (false, n) => format!("`{trend}` ({n} not anchored)"),
        };
        s.push_str(&format!(
            "| {} | {latest} | {rate} | {change} | {integrity} | {trend} | {} |\n",
            crate::term::md_text(&r.name),
            r.latest
                .as_ref()
                .and_then(|p| p.subject.as_ref())
                .map_or("-".into(), |s| crate::term::md_text(&s.name))
        ));
    }
    if let Some(b) = f.repositories.first().map(|r| r.latest_basis.as_str()) {
        s.push_str(&format!(
            "\nLatest is decided by: {}.\n",
            match b {
                "log" => "transparency-log order",
                "signed" => "signed report time",
                _ => "each report's self-reported time (pass --log or --evidence-key to anchor it)",
            }
        ));
    }
    if f.repositories.iter().any(|r| r.unanchored > 0) {
        s.push_str("\nNot anchored: no logged decision cites these reports, or they have no seal of the key. They are never the latest, and change and trend leave them out: gate them with --log, or seal them.\n");
    }
    let newer: Vec<String> = f.repositories.iter().filter_map(claims_newer).collect();
    if !newer.is_empty() {
        s.push_str("\nNewer than the latest here by the time that they state themselves:\n\n");
        for line in newer {
            s.push_str(&format!("- {}\n", crate::term::md_text(&line)));
        }
    }
    if f.repositories.iter().any(|r| !r.skipped.is_empty()) {
        s.push_str("\nNot read, so a newer result may be missing (counted as inconclusive, never as a pass):\n\n");
        for r in &f.repositories {
            for why in &r.skipped {
                s.push_str(&format!(
                    "- {}: {}\n",
                    crate::term::md_text(&r.name),
                    crate::term::md_text(why)
                ));
            }
        }
    }
    if f.repositories.iter().any(|r| !r.notes.is_empty()) {
        s.push_str("\nNot older than the latest here, and not here (accepted by the gate, whatever their own verdict; not counted):\n\n");
        for r in &f.repositories {
            for note in &r.notes {
                s.push_str(&format!(
                    "- {}: {}\n",
                    crate::term::md_text(&r.name),
                    crate::term::md_text(note)
                ));
            }
        }
    }
    let misfiled = misfiled(&f.repositories);
    if f.repositories.iter().any(|r| !r.other_subjects.is_empty()) {
        s.push_str("\nReports about more than one subject of a kind, so the trend may mix them (fine for a renamed project or several models):\n\n");
        for r in f
            .repositories
            .iter()
            .filter(|r| !r.other_subjects.is_empty())
        {
            s.push_str(&format!(
                "- {}: {}\n",
                crate::term::md_text(&r.name),
                crate::term::md_text(&r.other_subjects.join(", "))
            ));
        }
    }
    if misfiled.iter().any(Option::is_some) {
        s.push_str(
            "\nPerhaps in the wrong directory (counted as inconclusive, never as a pass):\n\n",
        );
        for (r, other) in f.repositories.iter().zip(misfiled) {
            let Some(other) = other else { continue };
            s.push_str(&format!(
                "- {}: the latest seems to be a report of {}\n",
                crate::term::md_text(&r.name),
                crate::term::md_text(&other)
            ));
        }
    }
    s.push_str(&format!(
        "\n{} repositories: {}\n",
        f.repositories.len(),
        f.summary
            .iter()
            .map(|(k, v)| format!("{v} {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    s
}
