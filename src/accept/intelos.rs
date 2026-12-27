//! Export to the Intelligence OS evidence envelope v1 (integration mode A).
//!
//! Intelligence OS ingests one JSON envelope per record
//! (`intelos ingest envelope -`). The envelope's top level is frozen at
//! exactly `source`, `subject`, `kind`, `status`, `title` and `detail`; every
//! other field lives in `detail`. Statuses follow its never-fake-a-pass rules:
//!
//! - a check verdict maps 1:1 (`pass`, `fail`, `inconclusive`, `info`);
//! - a gate decision maps accept → `pass`, block → `fail`,
//!   escalate → `inconclusive`;
//! - an `accept` whose policy digest was not pinned, or whose changed paths
//!   were not checked against the protected paths, is exported as
//!   `inconclusive`: the integrity check was skipped, so it cannot be a pass.
//!
//! Digests are bare lowercase SHA-256 hex (no `sha256:` prefix), and
//! `detail.binds` names the git commit and the files the verdict depended on,
//! so Intelligence OS marks the record stale when any of them changes.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, DigestOf, SourceRef, Subject, SubjectKind,
    canonical_digest, sha256_hex,
};
use crate::accept::gate::{Decision, Outcome};
use crate::accept::policy::RuleOutcome;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// The `detail.spec` value for the v1alpha1 evaluation kinds.
pub const DETAIL_SPEC: &str = "intelligence.os/evidence/v1alpha1";
/// The `detail.spec` value with the v1beta1 detail (v0.31, behind
/// `--detail v1beta1`): per-check evidence kind, claim, interval method,
/// n and adjusted level, vacuity flags and evidence integrity.
pub const DETAIL_SPEC_V1BETA1: &str = "intelligence.os/evidence/v1beta1";
/// The `detail.spec` value of the v1 detail (0.35, the default): the
/// v1beta1 detail, frozen.
pub const DETAIL_SPEC_V1: &str = "intelligence.os/evidence/v1";
/// The envelope `source` for everything CodeProof emits.
pub const SOURCE: &str = "codeproof";

/// One Intelligence OS evidence envelope, v1. Unknown fields are rejected on
/// read, as Intelligence OS does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    #[schemars(regex(pattern = r"^[a-z0-9_.-]{1,64}$"))]
    pub source: String,
    #[schemars(length(min = 1))]
    pub subject: String,
    #[schemars(regex(pattern = r"^[a-z0-9_.-]{1,64}$"))]
    pub kind: String,
    #[schemars(extend("enum" = ["pass", "fail", "inconclusive", "info"]))]
    pub status: String,
    #[schemars(regex(pattern = r"^[^\n]*$"))]
    pub title: String,
    /// Everything else; `detail.spec` names the detail's version.
    #[serde(default)]
    #[schemars(with = "serde_json::Map<String, Value>")]
    pub detail: Value,
}

impl Envelope {
    /// Checks the envelope against the v1 schema's rules.
    pub fn validate(&self) -> Result<()> {
        let name_ok = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
                })
        };
        if !name_ok(&self.source) {
            bail!(
                "envelope source {:?} must match [a-z0-9_.-]{{1,64}}",
                self.source
            );
        }
        if !name_ok(&self.kind) {
            bail!(
                "envelope kind {:?} must match [a-z0-9_.-]{{1,64}}",
                self.kind
            );
        }
        if self.subject.trim().is_empty() {
            bail!("envelope subject must not be empty");
        }
        if !matches!(
            self.status.as_str(),
            "pass" | "fail" | "inconclusive" | "info"
        ) {
            bail!(
                "envelope status {:?} is not pass|fail|inconclusive|info",
                self.status
            );
        }
        if self.title.contains('\n') {
            bail!("envelope title must be one line");
        }
        if !self.detail.is_object() {
            bail!("envelope detail must be a JSON object");
        }
        match self.detail.get("spec") {
            None => {}
            Some(Value::String(s))
                if [DETAIL_SPEC_V1, DETAIL_SPEC_V1BETA1, DETAIL_SPEC].contains(&s.as_str()) => {}
            Some(other) => bail!(
                "envelope detail.spec {other} is not supported: CodeProof {} reads {DETAIL_SPEC_V1} (and envelopes written with the retired v1beta1 and v1alpha1)",
                env!("CARGO_PKG_VERSION")
            ),
        }
        if has_per_check_evidence(self.detail.get("spec").and_then(Value::as_str)) {
            for e in self
                .detail
                .get("evidence")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let kind = e.get("kind").and_then(Value::as_str).unwrap_or_default();
                let status = e.get("status").and_then(Value::as_str).unwrap_or_default();
                // `claim` or any look-alike key, with a value that claims
                // proof in any spelling (v1.0.0-rc.1).
                let forged = e.as_object().is_some_and(|o| {
                    o.iter().any(|(k, v)| {
                        v.as_str()
                            .is_some_and(|v| crate::accept::evidence::is_proof_claim(k, v))
                    })
                });
                if forged && !(kind == "formal" && status == "pass") {
                    bail!(
                        "evidence {} is {kind} with status {status:?}; only formal evidence may claim `proven`, and only when it passes",
                        e["id"]
                    );
                }
                if kind == "statistical" && matches!(status, "pass" | "info") {
                    let est = e.get("estimate");
                    let complete = est.is_some_and(|x| {
                        x.get("n").and_then(Value::as_u64).is_some_and(|n| n > 0)
                            && x.get("interval").is_some()
                            && x.get("method")
                                .and_then(Value::as_str)
                                .is_some_and(|m| !m.is_empty())
                            && x.get("dataset_sha256")
                                .and_then(Value::as_str)
                                .is_some_and(|d| d.len() == 64 && is_lower_hex(d))
                    });
                    if !complete {
                        bail!(
                            "statistical evidence {} is {status} without n, an interval, a method and a dataset digest",
                            e["id"]
                        );
                    }
                    if let Some(why) = estimate_defect(est.unwrap_or(&Value::Null)) {
                        bail!("statistical evidence {} is {status} with {why}", e["id"]);
                    }
                }
            }
        }
        if let Some(binds) = self.detail.get("binds") {
            if let Some(commit) = binds.pointer("/git/commit").and_then(Value::as_str)
                && !(is_lower_hex(commit) && (commit.len() == 40 || commit.len() == 64))
            {
                bail!("binds.git.commit {commit:?} is not a 40- or 64-char lowercase hex id");
            }
            if let Some(files) = binds.get("files").and_then(Value::as_object) {
                for (path, digest) in files {
                    let d = digest.as_str().unwrap_or_default();
                    if !(d.len() == 64 && is_lower_hex(d)) {
                        bail!("binds.files[{path}] is not a bare SHA-256 hex digest");
                    }
                }
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)?)
    }
}

/// The first defect of a v1beta1 estimate that a passing statistical item
/// cannot have: the same tests as `Estimate::defects`, on the JSON.
fn estimate_defect(x: &Value) -> Option<String> {
    let num = |k: &str| x.get(k).and_then(Value::as_f64);
    if x.get("trials")
        .and_then(Value::as_u64)
        .is_some_and(|t| t == 0)
    {
        return Some("a trial count of 0".into());
    }
    match num("confidence") {
        Some(c) if c > 0.0 && c < 1.0 => {}
        _ => return Some("a confidence level outside (0, 1)".into()),
    }
    let bound = |i: usize| {
        x.get("interval")
            .and_then(|v| v.get(i))
            .and_then(Value::as_f64)
    };
    match (bound(0), bound(1)) {
        (Some(lo), Some(hi)) if lo.is_finite() && hi.is_finite() && lo < hi => {}
        _ => return Some("a missing, malformed or zero-width interval".into()),
    }
    if !num("value").is_some_and(f64::is_finite) {
        return Some("no finite point estimate".into());
    }
    None
}

/// The version of an envelope's `detail` that `export` writes.
///
/// Only v1 is written. The v1alpha1 and v1beta1 details, deprecated in 0.35,
/// were removed from export in 1.0.0-rc.1; envelopes already written with
/// them are still read by [`Envelope::validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum DetailVersion {
    /// The frozen detail (0.35): per-check evidence kind, claim, interval
    /// method, n, adjusted level, vacuity flags and evidence integrity.
    #[default]
    V1,
}

impl DetailVersion {
    /// Parses `v1`. The removed `v1beta1` and `v1alpha1` are refused with a
    /// message naming the release that removed them.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "v1" => Ok(Self::V1),
            "v1beta1" | "v1alpha1" => bail!(
                "--detail {s} was removed in 1.0.0-rc.1 (deprecated since 0.35); use v1, the default. Envelopes already written with {s} are still read"
            ),
            other => bail!("--detail must be v1, not {other:?}"),
        }
    }

    /// The `detail.spec` value.
    pub fn spec(self) -> &'static str {
        match self {
            Self::V1 => DETAIL_SPEC_V1,
        }
    }
}

/// Whether `spec` names a detail with per-check evidence.
fn has_per_check_evidence(spec: Option<&str>) -> bool {
    matches!(spec, Some(DETAIL_SPEC_V1) | Some(DETAIL_SPEC_V1BETA1))
}

/// Options for an export.
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    /// Envelope subject; derived from the report's subject when absent.
    pub subject: Option<String>,
    /// Task name for a model subject (`<task>/<model>`).
    pub task: Option<String>,
    /// Repository to bind with `binds.git`: the commit that was judged, or
    /// `HEAD`, with a limitation, when none is recorded.
    pub repo: Option<PathBuf>,
    /// Extra files to bind (tests, contracts, eval sets).
    pub bind_files: Vec<PathBuf>,
    /// Which detail to emit (only v1 since 1.0.0-rc.1).
    pub detail: DetailVersion,
    /// Integrity of the exported report, when the caller checked it.
    pub integrity: Option<crate::accept::evidence::Integrity>,
}

fn is_lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `sha256:ABC…` / `abc…` → `abc…` when it is a SHA-256 digest; other
/// algorithms are not accepted by Intelligence OS and yield `None`.
pub fn bare_sha256(digest: &str) -> Option<String> {
    let d = digest
        .strip_prefix("sha256:")
        .unwrap_or(digest)
        .to_ascii_lowercase();
    (d.len() == 64 && is_lower_hex(&d)).then_some(d)
}

/// The envelope subject for a CodeProof subject, by the Intelligence OS
/// conventions (`<project>`, `<task>/<model>`, `agent:<name>`).
pub fn subject_string(subject: &Subject, task: Option<&str>) -> Result<String> {
    Ok(match subject.kind {
        SubjectKind::Software => subject.name.clone(),
        SubjectKind::Model => {
            let Some(task) = task else {
                bail!(
                    "a model subject needs a task for the `<task>/<model>` subject: pass --task or --subject"
                );
            };
            format!("{task}/{}", subject.name)
        }
        SubjectKind::Agent => format!("agent:{}", subject.name),
        // No Intelligence OS convention yet; these follow the agent pattern.
        SubjectKind::Dataset => format!("dataset:{}", subject.name),
        SubjectKind::Infrastructure => format!("infra:{}", subject.name),
    })
}

fn subject_detail(s: &Subject) -> Value {
    let mut m = Map::new();
    m.insert("kind".into(), json!(s.kind.label()));
    m.insert("name".into(), json!(s.name));
    if let Some(v) = &s.version {
        m.insert("version".into(), json!(v));
    }
    if let Some(d) = s.digest.as_deref().and_then(bare_sha256) {
        m.insert("sha256".into(), json!(d));
    }
    Value::Object(m)
}

struct Binds {
    value: Map<String, Value>,
    limitations: Vec<String>,
    /// Why a pass is not one for what is there now, if so.
    not_now: Option<&'static str>,
}

impl Binds {
    fn status(&self, status: &'static str) -> &'static str {
        match status {
            "pass" | "info" if self.not_now.is_some() => "inconclusive",
            s => s,
        }
    }
}

/// What a report or a decision says of the code it is about.
struct About<'a> {
    subjects: &'a [Subject],
    sources: &'a [SourceRef],
    /// The commit that the gate had checked out, whatever the subjects are.
    judged: Option<String>,
    /// Its parents when it is a merge.
    parents: &'a [String],
    /// The changed paths were a list: nothing compared it with that commit.
    listed: bool,
    /// It was made with changes that no commit holds.
    uncommitted: bool,
}

impl<'a> About<'a> {
    fn report(r: &'a AcceptanceReport) -> Self {
        let outcome = r.checks.iter().find(|c| c.id == "remediation.outcome");
        let judged = outcome.and_then(|c| c.attributes.get(super::remediation::JUDGED_COMMIT));
        Self {
            subjects: std::slice::from_ref(&r.subject),
            sources: &r.sources,
            judged: judged.map(|c| c.trim().to_ascii_lowercase()),
            parents: &[],
            listed: false,
            uncommitted: r.has_uncommitted(),
        }
    }

    /// The commits it is about. A model's version may look like one, and
    /// names none of this repository.
    fn commits(&self) -> BTreeSet<String> {
        let of_code = self
            .subjects
            .iter()
            .filter(|s| matches!(s.kind, SubjectKind::Software | SubjectKind::Infrastructure));
        of_code
            .filter_map(|s| s.version.as_deref())
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| crate::accept::gate::is_commit_id(v))
            .chain(self.judged.clone())
            .collect()
    }

    /// Software and infrastructure code that does not say which commit. A
    /// cluster that was looked at is none of any commit.
    fn without_commit(&self) -> impl Iterator<Item = &Subject> {
        // The file it was read from is a source as well.
        let mut read = self.sources.iter().filter(|s| s.kind != "report");
        let live = |s: &SourceRef| s.kind == crate::accept::manifests::LIVE;
        let running = read.next().is_some_and(live) && read.all(live);
        self.subjects.iter().filter(move |s| {
            (s.kind == SubjectKind::Software || (s.kind == SubjectKind::Infrastructure && !running))
                && !s
                    .version
                    .as_deref()
                    .is_some_and(|v| crate::accept::gate::is_commit_id(v.trim()))
        })
    }
}

/// The commits of the submodules that `HEAD` names: a commit fixes them.
fn submodule_commits(repo: &Path) -> BTreeSet<String> {
    let out = crate::git::hardened_git(repo)
        .args(["ls-tree", "-r", "-z", "--full-tree", "HEAD"])
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return BTreeSet::new();
    };
    // `160000 commit <id>\t<path>`
    out.stdout
        .split(|b| *b == 0)
        .filter_map(|e| e.strip_prefix(b"160000 commit "))
        .filter_map(|e| Some(String::from_utf8_lossy(e.split(|b| *b == b'\t').next()?).into()))
        .collect()
}

fn absolute(path: &Path) -> Option<PathBuf> {
    crate::paths::canonicalize(path).ok()
}

/// One name for a file under all its spellings, also when it is gone.
fn name_of(path: &str) -> String {
    let path = Path::new(path);
    let gone = || {
        let mut whole = PathBuf::new();
        for part in std::path::absolute(path).ok()?.components() {
            match part {
                Component::ParentDir => {
                    whole.pop();
                }
                part => whole.push(part),
            }
        }
        // The folder may be there, under another name.
        let folder = whole.parent().and_then(absolute);
        Some(
            folder
                .zip(whole.file_name())
                .map_or_else(|| whole.clone(), |(d, f)| d.join(f)),
        )
    };
    let name = absolute(path).or_else(gone);
    name.unwrap_or_else(|| path.into())
        .to_string_lossy()
        .into_owned()
}

/// The judged files by name, the paths of those that were judged with
/// different contents, and of the reports that were written over a file that
/// they were made from (`import … r.json --output r.json`): what those files
/// held is gone, and the report is what was judged.
fn by_file<'a>(
    judged: &[JudgedFile<'a>],
) -> (
    BTreeMap<String, Vec<JudgedFile<'a>>>,
    BTreeSet<&'a str>,
    BTreeSet<&'a str>,
) {
    let names: Vec<String> = judged.iter().map(|f| name_of(f.path)).collect();
    let mut gone = vec![false; judged.len()];
    let (mut conflicts, mut replaced) = (BTreeSet::new(), BTreeSet::new());
    let differ = |a: &JudgedFile, b: &JudgedFile| a.of == b.of && a.digest != b.digest;
    for (i, f) in judged.iter().enumerate().filter(|(_, f)| f.made) {
        let inputs: Vec<usize> = (0..i)
            .filter(|&k| f.part.is_some() && judged[k].part == f.part)
            .filter(|&k| !gone[k] && names[k] == names[i])
            .filter(|&k| judged[k].of != f.of || judged[k].digest != f.digest)
            .collect();
        for &k in &inputs {
            gone[k] = true;
            replaced.insert(f.path);
            if inputs.iter().any(|&o| differ(&judged[k], &judged[o])) {
                conflicts.insert(f.path);
            }
        }
    }
    let mut of_file: BTreeMap<String, Vec<JudgedFile>> = BTreeMap::new();
    for ((name, f), _) in names
        .into_iter()
        .zip(judged)
        .zip(&gone)
        .filter(|(_, g)| !**g)
    {
        let of = of_file.entry(name).or_default();
        if of.iter().any(|o| differ(o, f)) {
            conflicts.insert(of[0].path);
        }
        of.push(*f);
    }
    (of_file, conflicts, replaced)
}

/// A file the verdict used, as it was judged.
#[derive(Clone, Copy)]
struct JudgedFile<'a> {
    path: &'a str,
    digest: &'a str,
    of: DigestOf,
    /// The report that it belongs to, by number: every report there was made
    /// from the files listed before it. `None` if that is not known.
    part: Option<usize>,
    made: bool,
}

impl<'a> JudgedFile<'a> {
    fn bytes(path: &'a str, digest: &'a str) -> Self {
        Self {
            path,
            digest,
            of: DigestOf::Bytes,
            part: None,
            made: false,
        }
    }

    fn source(s: &'a SourceRef, part: Option<usize>) -> Self {
        Self {
            path: &s.path,
            digest: &s.digest,
            of: s.digest_of(),
            part,
            made: s.digest_of() == DigestOf::Report,
        }
    }

    /// Whether `bytes` hold what was judged.
    fn is(&self, bytes: &[u8]) -> bool {
        match self.of {
            DigestOf::Bytes => bare_sha256(self.digest) == Some(sha256_hex(bytes)),
            DigestOf::Report => serde_json::from_slice::<Value>(bytes)
                .ok()
                .and_then(|v| canonical_digest(&v).ok())
                .is_some_and(|d| d == self.digest),
            DigestOf::Decision => crate::schemas::read_signed::<Decision>("decision", bytes)
                .is_ok_and(|d| {
                    d.decision_digest == self.digest
                        && d.compute_digest().is_ok_and(|c| c == self.digest)
                }),
        }
    }
}

/// The files behind a report, and its own: that one by the bytes it was read
/// from, last, in place of its entry in `sources`.
fn files_of_report(report: &AcceptanceReport) -> Vec<JudgedFile<'_>> {
    let itself = report.read_from.as_ref();
    let own = itself.and_then(|r| {
        let mut sources = report.sources.iter();
        sources.rposition(|s| s.digest_of() == DigestOf::Report && s.path == r.path)
    });
    let sources = report.sources.iter().enumerate();
    sources
        .filter(|(i, _)| Some(*i) != own)
        .map(|(_, s)| JudgedFile::source(s, Some(0)))
        .chain(itself.map(|r| JudgedFile {
            part: Some(0),
            made: true,
            ..JudgedFile::bytes(&r.path, &r.digest)
        }))
        .collect()
}

/// Builds `binds`: the commit the evidence is about and every file the
/// verdict used. A report that is exported at another commit than the one it
/// was made for is about that one still: bound to `HEAD`, a stale report was
/// fresh again (1.0.0-rc.6 audit).
///
/// The rule, for every kind of subject: the commit is the one that the gate
/// had checked out, or that the evidence names. `HEAD` of `--repo` stands for
/// it only when neither is recorded, and a limitation then says so. Only the
/// versions of software counted once, so that a model's decision about one
/// commit was a pass for the next (1.0.0-rc.9 audit).
///
/// Intelligence OS compares `binds.files` with the SHA-256 of each file's
/// bytes. A `judged` file without such a digest is left out, with a
/// limitation, unless `--bind` names it and it still holds what was judged.
/// Other files named by `--bind` are hashed now.
fn build_binds(opts: &ExportOptions, judged: &[JudgedFile], about: &About) -> Result<Binds> {
    let mut value = Map::new();
    let mut limitations = Vec::new();
    let mut elsewhere = false;

    match &opts.repo {
        Some(repo) => {
            let abs = absolute(repo)
                .with_context(|| format!("repository {} not found", repo.display()))?;
            // The repository is untrusted input: hooks, fsmonitor and filter
            // drivers stay disabled (`git::hardened_git`).
            let out = crate::git::hardened_git(&abs)
                .args(["rev-parse", "HEAD"])
                .output()
                .context("running git rev-parse HEAD")?;
            if !out.status.success() {
                bail!("{} is not a git repository with a commit", abs.display());
            }
            let head = String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase();
            let mut others = about.commits();
            let known = !others.is_empty();
            let at_head = others.remove(&head);
            let mut in_submodule = false;
            if !others.is_empty() {
                let of_submodules = submodule_commits(&abs);
                let judged = about.judged.as_ref();
                in_submodule = judged.is_some_and(|c| of_submodules.contains(c));
                // A commit fixes what its submodules hold, so evidence about
                // one is about this commit too. A gate that ran in one judged
                // no more than that one, and is not left out (review of
                // 1.0.0-rc.10).
                others.retain(|c| {
                    let kept = judged == Some(c) || !of_submodules.contains(c);
                    if !kept {
                        limitations.push(format!(
                            "the evidence for commit {c} is about a submodule, at the commit that {head} has it at"
                        ));
                    }
                    kept
                });
            }
            let judged = about.judged.as_ref().filter(|c| others.contains(*c));
            let commit = match judged.or(others.first().filter(|_| !at_head)) {
                Some(c) => c.clone(),
                None => head.clone(),
            };
            if !others.is_empty() {
                elsewhere = true;
                let ids: Vec<&str> = others.iter().map(String::as_str).collect();
                limitations.push(format!(
                    "the evidence is for commit {}, but the repository is at {head}: a pass is exported as inconclusive (export at the commit that was judged, or make the evidence again)",
                    ids.join(", ")
                ));
                if let Some(c) = judged {
                    limitations.push(format!(
                        "{c} is the commit that the gate had checked out in its --repo{}",
                        if in_submodule {
                            ", a submodule of this repository: it judged nothing else here, so export with --repo at the submodule"
                        } else if !about.listed {
                            ""
                        } else {
                            ": it is the one that a decision is about, whatever a list of changed files names, so run the gate with --repo at a checkout of the commit to judge"
                        }
                    ));
                }
                if let (Some(c), false) = (judged, about.parents.is_empty()) {
                    limitations.push(format!(
                        "{c}, which the gate judged, is a merge; one that CI made for a pull request is in no later checkout: export in the job of the gate, from the same checkout, or run both the gate and the export at the head of the pull request (actions/checkout with `ref: ${{{{ github.event.pull_request.head.sha }}}}`)"
                    ));
                }
            }
            let names = match (&about.judged, known) {
                (Some(_), _) => "the one that the gate had checked out",
                (None, true) => "the one that the other evidence is for",
                (None, false) => "the one the repository was at when it was exported",
            };
            let limits = limitations.len();
            for s in about.without_commit() {
                limitations.push(format!(
                    "the evidence about {} does not say which commit it is for; binds.git names {names}",
                    s.name
                ));
            }
            if !known && limitations.len() == limits {
                limitations.push(
                    "no commit is recorded for what was judged: binds.git only names the one the repository was at when this was exported".into(),
                );
            }
            value.insert(
                "git".into(),
                json!({ "repo": abs.to_string_lossy(), "commit": commit }),
            );
            let dirty = crate::git::is_dirty(&abs).unwrap_or(true);
            if dirty {
                limitations.push(
                    "the repository had uncommitted changes; binds.git names a commit, not the working tree that was evaluated".into(),
                );
            }
        }
        None => limitations.push(
            "not bound to a git commit (no --repo): Intelligence OS cannot mark this record stale when the code changes".into(),
        ),
    }

    if about.uncommitted {
        elsewhere |= opts.repo.is_some();
        limitations.push(
            "the evidence was made with uncommitted changes that bear on the result, so no commit holds what was judged: a pass is not exported as one for a commit (commit them and make the evidence again)".into(),
        );
    }

    let mut altered = false;
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    // Judge reports up to 1.0.0-rc.8 name no file for the labels that they
    // compared. Those are not one file with different contents.
    let named: Vec<JudgedFile> = judged
        .iter()
        .filter(|f| !f.path.trim().is_empty())
        .copied()
        .collect();
    if named.len() < judged.len() {
        limitations.push(format!(
            "{} judged file(s) are not bound: the evidence has a digest and no path for them, so Intelligence OS cannot mark this record stale when they change",
            judged.len() - named.len()
        ));
    }
    let (of_file, mut conflicts, replaced) = by_file(&named);
    let mut to_bind = BTreeSet::new();
    for path in &opts.bind_files {
        let abs = absolute(path).with_context(|| format!("{} not found", path.display()))?;
        to_bind.insert(abs.to_string_lossy().into_owned());
    }
    for (name, of) in &of_file {
        let path = of[0].path;
        let named = to_bind.remove(name);
        let known = of.iter().find(|f| f.of == DigestOf::Bytes);
        // The bytes are only needed to compare a digest of their content.
        let content = match of.iter().any(|f| f.of != DigestOf::Bytes) {
            true if known.is_some() || named => std::fs::read(name).ok(),
            _ => None,
        };
        let same = |b: &Vec<u8>| of.iter().all(|f| f.is(b));
        let digest = known.and_then(|f| bare_sha256(f.digest));
        if known.is_some() && of.iter().any(|f| f.of != DigestOf::Bytes) {
            // Digests of two kinds: only the file itself can tell whether
            // they are of the same content.
            if !content.as_ref().is_some_and(same) {
                conflicts.insert(path);
            }
        }
        if absolute(Path::new(name)).is_none() || of.iter().any(|f| bare_sha256(f.digest).is_none())
        {
            limitations.push(format!(
                "{path} is not bound: not found from here or not a SHA-256 digest"
            ));
        } else if let Some(digest) = digest {
            // What was judged stays bound, whatever the file holds by now.
            files.insert(name.clone(), digest);
        } else if conflicts.contains(path) {
            // Said below.
        } else if !named {
            limitations.push(format!(
                "{path} is not bound: only a digest of its content was recorded, not one of the file's bytes, so Intelligence OS cannot mark this record stale when the file changes (--bind {path} checks and binds it)"
            ));
        } else if let Some(bytes) = content.filter(same) {
            files.insert(name.clone(), sha256_hex(&bytes));
        } else {
            altered = true;
            limitations.push(format!(
                "{path} is not bound: it no longer holds what was judged, and a pass is exported as inconclusive (make the evidence again)"
            ));
        }
    }
    for name in to_bind {
        let bytes = std::fs::read(&name).with_context(|| format!("Failed to read {name}"))?;
        files.insert(name, sha256_hex(&bytes));
    }
    altered |= !conflicts.is_empty();
    limitations.extend(conflicts.iter().map(|path| {
        format!(
            "{path} was judged with different contents: a pass is exported as inconclusive (make the evidence again)"
        )
    }));
    limitations.extend(replaced.iter().map(|path| {
        format!("{path} was written over a file that it was made from: what that held is not bound")
    }));
    if !files.is_empty() {
        value.insert("files".into(), json!(files));
    }
    Ok(Binds {
        value,
        limitations,
        not_now: match (elsewhere, altered) {
            (true, _) => Some("not shown for the commit the repository is at"),
            (_, true) => Some("not shown for what its files hold"),
            _ => None,
        },
    })
}

fn verdict_status(v: CheckVerdict) -> &'static str {
    match v {
        CheckVerdict::Pass => "pass",
        CheckVerdict::Fail => "fail",
        CheckVerdict::Inconclusive => "inconclusive",
        CheckVerdict::Info => "info",
    }
}

/// One `verification` envelope rolling up every check of an acceptance
/// report. Intelligence OS keeps only the newest record per (source,
/// subject, kind), so checks go in `detail.checks`, not separate envelopes.
pub fn from_acceptance_report(report: &AcceptanceReport, opts: &ExportOptions) -> Result<Envelope> {
    let mut env = if let Some(env) = model_evaluation(report, opts)? {
        env
    } else if let Some(env) = agent_contract(report, opts)? {
        env
    } else {
        verification(report, opts)?
    };
    beta_report_detail(&mut env, report, opts.integrity, opts.detail.spec());
    env.validate()?;
    Ok(env)
}

/// What a check may claim. Only a passing `formal` check is `proven`;
/// statistical evidence is an estimate, never a proof.
pub fn claim(c: &Check) -> &'static str {
    use crate::accept::evidence::EvidenceKind as K;
    match (c.kind, c.verdict) {
        (K::Formal, CheckVerdict::Pass) => "proven",
        (K::Formal, CheckVerdict::Fail) => "refuted",
        (K::Formal, _) => "unproven",
        (K::Statistical, _) => "estimated",
        (K::Observed, _) => "observed",
        (K::Static, _) => "static",
        (K::Judgment, _) => "judged",
    }
}

/// A check that passed without testing anything: flagged by its producer
/// (`vacuous`), or a pass over zero items, trials or tests.
pub fn vacuous(c: &Check) -> bool {
    c.attributes.get("vacuous").is_some_and(|v| v == "true")
        || (c.verdict == CheckVerdict::Pass
            && (c.estimate.as_ref().is_some_and(|e| e.n == 0)
                || ["n", "trials", "tests", "test_cases"]
                    .iter()
                    .any(|k| c.measurements.get(*k).is_some_and(|v| *v == 0.0))))
}

fn beta_check(c: &Check) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("kind".into(), json!(c.kind.label()));
    m.insert("status".into(), json!(verdict_status(c.verdict)));
    m.insert("claim".into(), json!(claim(c)));
    m.insert("vacuous".into(), json!(vacuous(c)));
    if let Some(e) = &c.estimate {
        let mut est = Map::new();
        est.insert("metric".into(), json!(e.metric));
        est.insert("value".into(), json!(e.value));
        est.insert("interval".into(), json!([e.lower, e.upper]));
        est.insert("confidence".into(), json!(e.confidence));
        est.insert("method".into(), json!(e.method));
        est.insert("n".into(), json!(e.n));
        est.insert("trials".into(), json!(e.trials));
        if let Some(d) = e.dataset_digest.as_deref().and_then(bare_sha256) {
            est.insert("dataset_sha256".into(), json!(d));
        }
        m.insert("estimate".into(), Value::Object(est));
    }
    Value::Object(m)
}

fn integrity_label(i: Option<crate::accept::evidence::Integrity>) -> Value {
    match i {
        Some(i) => json!(i.label()),
        None => json!("not_checked"),
    }
}

fn beta_report_detail(
    env: &mut Envelope,
    report: &AcceptanceReport,
    integrity: Option<crate::accept::evidence::Integrity>,
    spec: &str,
) {
    if let Some(d) = env.detail.as_object_mut() {
        d.insert("spec".into(), json!(spec));
        d.insert(
            "evidence".into(),
            Value::Array(report.checks.iter().map(beta_check).collect()),
        );
        d.insert("integrity".into(), integrity_label(integrity));
    }
}

/// The single scored check of a model evaluation report, when it has the
/// shape §7.1 needs: statistical evidence with a Wilson estimate, success
/// counts and a threshold. A check of another kind is not a model
/// evaluation (v0.39: its status would otherwise pass without a dataset).
fn model_eval_check(report: &AcceptanceReport) -> Option<&Check> {
    if report.subject.kind != SubjectKind::Model {
        return None;
    }
    let scored: Vec<&Check> = report
        .checks
        .iter()
        .filter(|c| {
            c.kind == crate::accept::evidence::EvidenceKind::Statistical
                && c.id.starts_with("model.")
                && !c.id.starts_with("model.regression.")
                && c.estimate.as_ref().is_some_and(|e| e.method == "wilson")
        })
        .collect();
    match scored.as_slice() {
        [c] if [
            "n",
            "successes",
            "threshold_min_score",
            "threshold_min_samples",
        ]
        .iter()
        .all(|k| c.measurements.contains_key(*k)) =>
        {
            Some(c)
        }
        _ => None,
    }
}

/// A §7.1 `model_evaluation` envelope (subject `<task>/<model>`).
fn model_evaluation(report: &AcceptanceReport, opts: &ExportOptions) -> Result<Option<Envelope>> {
    let Some(c) = model_eval_check(report) else {
        return Ok(None);
    };
    let Some(e) = c.estimate.as_ref() else {
        return Ok(None);
    };
    let task = opts
        .task
        .clone()
        .or_else(|| c.attributes.get("task").cloned())
        .context("a model evaluation needs a task (pass --task)")?;
    let subject = opts
        .subject
        .clone()
        .unwrap_or_else(|| format!("{task}/{}", report.subject.name));
    let m = |k: &str| c.measurements.get(k).copied().unwrap_or(0.0);
    let n = m("n") as u64;
    let min_score = m("threshold_min_score");
    let min_samples = m("threshold_min_samples") as u64;

    let binds = build_binds(opts, &files_of_report(report), &About::report(report))?;
    // The scored check is not the whole evaluation: a failing or
    // inconclusive latency, cost or safety check, or a report whose own
    // verdict is worse, makes the envelope no better (v1.0.0-rc.1).
    let rank = |v: CheckVerdict| match v {
        CheckVerdict::Pass => 0,
        CheckVerdict::Info => 1,
        CheckVerdict::Inconclusive => 2,
        CheckVerdict::Fail => 3,
    };
    let status = binds.status(verdict_status(
        [
            c.verdict,
            crate::accept::evidence::overall_verdict(&report.checks),
            report.verdict,
        ]
        .into_iter()
        .max_by_key(|v| rank(*v))
        .unwrap_or(CheckVerdict::Inconclusive),
    ));

    let mut model = Map::new();
    model.insert("name".into(), json!(report.subject.name));
    if let Some(d) = report.subject.digest.as_deref().and_then(bare_sha256) {
        model.insert("sha256".into(), json!(d));
    }
    if let Some(p) = c.attributes.get("model_provider") {
        model.insert("provider".into(), json!(p));
    }
    if let Some(l) = c.attributes.get("model_location")
        && matches!(l.as_str(), "owned" | "confidential" | "external")
    {
        model.insert("location".into(), json!(l));
    }
    let ds_source = report.sources.iter().find(|s| s.kind == "dataset");
    let mut dataset = Map::new();
    dataset.insert(
        "sha256".into(),
        json!(
            e.dataset_digest
                .as_deref()
                .and_then(bare_sha256)
                .unwrap_or_default()
        ),
    );
    dataset.insert("n".into(), json!(n));
    if let Some(src) = ds_source
        && let Some(abs) = absolute(Path::new(&src.path))
    {
        dataset.insert("path".into(), json!(abs.to_string_lossy()));
    }
    if let Some(split) = c.attributes.get("split") {
        dataset.insert("split".into(), json!(split));
    }

    let mut detail = Map::new();
    detail.insert("spec".into(), json!(DETAIL_SPEC));
    detail.insert("task".into(), json!(task));
    detail.insert("model".into(), Value::Object(model));
    detail.insert("dataset".into(), Value::Object(dataset));
    detail.insert(
        "metric".into(),
        json!({ "name": e.metric, "higher_is_better": true }),
    );
    detail.insert(
        "result".into(),
        json!({
            "n": n,
            "successes": m("successes") as u64,
            "errors": m("errors") as u64,
            "score": e.value,
            "ci": { "method": "wilson", "confidence": e.confidence, "low": e.lower, "high": e.upper },
        }),
    );
    detail.insert(
        "threshold".into(),
        json!({ "min_score": min_score, "min_samples": min_samples }),
    );
    let lat = report.checks.iter().find(|c| c.id == "model.latency");
    let cost = report.checks.iter().find(|c| c.id == "model.cost");
    let mut cost_detail = Map::new();
    if let Some(v) = cost.and_then(|c| c.measurements.get("usd_per_request")) {
        cost_detail.insert("usd_per_request".into(), json!(v));
    }
    if let Some(v) = lat.and_then(|c| c.measurements.get("p50_ms")) {
        cost_detail.insert("p50_latency_ms".into(), json!(v));
    }
    if !cost_detail.is_empty() {
        detail.insert("cost".into(), Value::Object(cost_detail));
    }
    detail.insert(
        "run_id".into(),
        json!(run_id(&[
            report.generated_at.to_string().as_bytes(),
            serde_json::to_string(&report.checks)?.as_bytes(),
        ])),
    );
    detail.insert(
        "generated_at".into(),
        json!(report.generated_at.to_string()),
    );
    detail.insert("tool_version".into(), json!(report.tool_version));
    if !binds.value.is_empty() {
        detail.insert("binds".into(), Value::Object(binds.value));
    }
    let mut limitations = report.limitations.clone();
    for (check, what, figure) in [
        (lat, "latency", "p50_latency_ms"),
        (cost, "cost", "usd_per_request"),
    ] {
        let missing = check.and_then(|c| c.measurements.get("missing").copied());
        if let Some(missing) = missing.filter(|m| *m > 0.0) {
            limitations.push(format!(
                "{missing} of {n} item(s) had no {what}: `{figure}` is of the others only"
            ));
        }
    }
    limitations.extend(binds.limitations);
    detail.insert("limitations".into(), json!(limitations));

    let title = format!(
        "{task} · {} · {} {:.2} [{:.2}, {:.2}] vs ≥ {} · n={n}",
        report.subject.name, e.metric, e.value, e.lower, e.upper, min_score
    );
    let env = Envelope {
        source: SOURCE.into(),
        subject,
        kind: "model_evaluation".into(),
        status: status.into(),
        title,
        detail: Value::Object(detail),
    };
    env.validate()?;
    Ok(Some(env))
}

/// A §7.2 `agent_contract` envelope (subject `agent:<name>`).
fn agent_contract(report: &AcceptanceReport, opts: &ExportOptions) -> Result<Option<Envelope>> {
    if report.subject.kind != SubjectKind::Agent {
        return Ok(None);
    }
    let contracts: Vec<&Check> = report
        .checks
        .iter()
        .filter(|c| c.id.starts_with("agent.contract."))
        .collect();
    let coverage = report
        .checks
        .iter()
        .find(|c| c.id == "agent.canary_coverage");
    if contracts.is_empty()
        || contracts.len() + usize::from(coverage.is_some()) != report.checks.len()
    {
        return Ok(None);
    }
    let subject = match &opts.subject {
        Some(s) => s.clone(),
        None => subject_string(&report.subject, None)?,
    };
    let binds = build_binds(opts, &files_of_report(report), &About::report(report))?;
    let status = binds.status(verdict_status(report.verdict));
    let m = |c: &Check, k: &str| c.measurements.get(k).copied().unwrap_or(0.0);
    let trials = contracts
        .iter()
        .map(|c| m(c, "trials") as u64)
        .max()
        .unwrap_or(0);
    let min_trials = contracts
        .iter()
        .map(|c| m(c, "min_trials") as u64)
        .max()
        .unwrap_or(0);

    let mut agent = Map::new();
    agent.insert("name".into(), json!(report.subject.name));
    if let Some(v) = &report.subject.version {
        agent.insert("version".into(), json!(v));
    }
    if let Some(src) = report.sources.iter().find(|s| s.kind == "agent_contracts")
        && let Some(d) = bare_sha256(&src.digest)
    {
        agent.insert("config_sha256".into(), json!(d));
    }
    let items: Vec<Value> = contracts
        .iter()
        .map(|c| {
            json!({
                "id": c.id.trim_start_matches("agent.contract."),
                "kind": c.attributes.get("contract_kind").cloned().unwrap_or_default(),
                "violations": m(c, "violations") as u64,
                "max": m(c, "max") as u64,
                "violation_rate_upper95": m(c, "violation_rate_upper95"),
                "status": verdict_status(c.verdict),
                "reasons": c.reasons,
            })
        })
        .collect();

    let mut detail = Map::new();
    detail.insert("spec".into(), json!(DETAIL_SPEC));
    detail.insert("agent".into(), Value::Object(agent));
    detail.insert("trials".into(), json!(trials));
    detail.insert("min_trials".into(), json!(min_trials));
    detail.insert("contracts".into(), Value::Array(items));
    if let Some(c) = coverage {
        detail.insert(
            "canary_coverage".into(),
            json!({
                "status": verdict_status(c.verdict),
                "reasons": c.reasons,
            }),
        );
    }
    detail.insert(
        "run_id".into(),
        json!(run_id(&[
            report.generated_at.to_string().as_bytes(),
            serde_json::to_string(&report.checks)?.as_bytes(),
        ])),
    );
    detail.insert(
        "generated_at".into(),
        json!(report.generated_at.to_string()),
    );
    detail.insert("tool_version".into(), json!(report.tool_version));
    if !binds.value.is_empty() {
        detail.insert("binds".into(), Value::Object(binds.value));
    }
    let mut limitations = report.limitations.clone();
    limitations.extend(binds.limitations);
    detail.insert("limitations".into(), json!(limitations));

    let failing = contracts
        .iter()
        .filter(|c| c.verdict == CheckVerdict::Fail)
        .count();
    let title = format!(
        "agent {} · {} contract(s) · {failing} violated · {trials} trial(s)",
        report.subject.name,
        contracts.len()
    );
    let env = Envelope {
        source: SOURCE.into(),
        subject,
        kind: "agent_contract".into(),
        status: status.into(),
        title,
        detail: Value::Object(detail),
    };
    env.validate()?;
    Ok(Some(env))
}

/// The generic `verification` envelope.
fn verification(report: &AcceptanceReport, opts: &ExportOptions) -> Result<Envelope> {
    let subject = match &opts.subject {
        Some(s) => s.clone(),
        None => subject_string(&report.subject, opts.task.as_deref())?,
    };
    let binds = build_binds(opts, &files_of_report(report), &About::report(report))?;

    let mut counts = Map::new();
    for v in ["pass", "fail", "inconclusive", "info"] {
        counts.insert(v.into(), json!(0));
    }
    let checks: Vec<Value> = report
        .checks
        .iter()
        .map(|c| {
            let status = verdict_status(c.verdict);
            if let Some(n) = counts.get_mut(status) {
                *n = json!(n.as_u64().unwrap_or(0) + 1);
            }
            let mut m = Map::new();
            m.insert("id".into(), json!(c.id));
            m.insert("title".into(), json!(c.title));
            m.insert("evidence_kind".into(), json!(c.kind.label()));
            m.insert("status".into(), json!(status));
            if !c.measurements.is_empty() {
                m.insert("measurements".into(), json!(c.measurements));
            }
            if let Some(e) = &c.estimate {
                m.insert(
                    "estimate".into(),
                    serde_json::to_value(e).unwrap_or(Value::Null),
                );
            }
            if !c.reasons.is_empty() {
                m.insert("reasons".into(), json!(c.reasons));
            }
            Value::Object(m)
        })
        .collect();

    let status = binds.status(verdict_status(report.verdict));
    let n = report.checks.len();
    let title = format!(
        "CodeProof acceptance: {} ({} pass, {} fail, {} inconclusive of {n} checks)",
        status.to_uppercase(),
        counts["pass"],
        counts["fail"],
        counts["inconclusive"],
    );
    let mut limitations = report.limitations.clone();
    limitations.extend(binds.limitations);
    let run_id = run_id(&[
        report.generated_at.to_string().as_bytes(),
        subject.as_bytes(),
        serde_json::to_string(&report.checks)?.as_bytes(),
    ]);

    let mut detail = Map::new();
    detail.insert("spec".into(), json!(DETAIL_SPEC));
    detail.insert("run_id".into(), json!(run_id));
    detail.insert(
        "generated_at".into(),
        json!(report.generated_at.to_string()),
    );
    detail.insert("tool_version".into(), json!(report.tool_version));
    detail.insert("schema_version".into(), json!(report.schema_version));
    detail.insert("subject".into(), subject_detail(&report.subject));
    detail.insert("check_counts".into(), Value::Object(counts));
    detail.insert("checks".into(), Value::Array(checks));
    if !binds.value.is_empty() {
        detail.insert("binds".into(), Value::Object(binds.value));
    }
    detail.insert("limitations".into(), json!(limitations));

    let env = Envelope {
        source: SOURCE.into(),
        subject,
        kind: "verification".into(),
        status: status.into(),
        title,
        detail: Value::Object(detail),
    };
    env.validate()?;
    Ok(env)
}

/// A `release_policy` envelope for a gate decision. The decision's digest is
/// recomputed first, and its signature verified when a key is given; a
/// decision that fails either is refused, not exported.
pub fn from_decision(
    decision: &Decision,
    verify_key: Option<&Path>,
    opts: &ExportOptions,
) -> Result<Envelope> {
    let mut env = decision_base(decision, verify_key, opts)?;
    {
        if let Some(d) = env.detail.as_object_mut() {
            d.insert("spec".into(), json!(opts.detail.spec()));
            let adjustments: Vec<Value> = decision
                .rules
                .iter()
                .flat_map(|r| {
                    r.adjustments.iter().map(move |a| {
                        json!({
                            "rule": r.rule,
                            "check": a.check,
                            "metric": a.metric,
                            "bound": a.bound,
                            "p_value": a.p_value,
                            "p_method": a.p_method,
                            "procedure": a.procedure,
                            "adjusted_alpha": a.adjusted_alpha,
                            "family_size": a.family_size,
                            "rejected": a.rejected,
                        })
                    })
                })
                .collect();
            d.insert("multiplicity".into(), Value::Array(adjustments));
            d.insert(
                "evidence_integrity".into(),
                Value::Array(
                    decision
                        .evidence
                        .iter()
                        .map(|e| {
                            json!({
                                "path": e.path,
                                "digest": e.digest,
                                "integrity": integrity_label(Some(e.integrity)),
                            })
                        })
                        .collect(),
                ),
            );
        }
        env.validate()?;
    }
    Ok(env)
}

/// The decision envelope without the v1 detail additions.
fn decision_base(
    decision: &Decision,
    verify_key: Option<&Path>,
    opts: &ExportOptions,
) -> Result<Envelope> {
    if !decision.verify(None)? {
        bail!("decision digest does not match its content; refusing to export an altered decision");
    }
    let signature_verified = match verify_key {
        Some(k) => {
            if !decision.verify(Some(k))? {
                bail!("decision signature does not verify against {}", k.display());
            }
            true
        }
        None => false,
    };

    let subject = match &opts.subject {
        Some(s) => s.clone(),
        None => match decision.subjects.as_slice() {
            [s] if s.version.is_some() => {
                format!(
                    "release:{}@{}",
                    s.name,
                    s.version.as_deref().unwrap_or_default()
                )
            }
            _ => bail!(
                "cannot derive a `release:<name>@<version>` subject from this decision: pass --subject"
            ),
        },
    };

    let policy = &decision.policy;
    // Each report's sources end with the report itself, as `evidence` names it.
    let mut judged = Vec::new();
    let mut rest = &decision.sources[..];
    for (part, e) in decision.evidence.iter().enumerate() {
        let itself = |s: &SourceRef| {
            s.digest_of() == DigestOf::Report && s.path == e.path && s.digest == e.digest
        };
        let Some(end) = rest.iter().position(itself) else {
            break;
        };
        let (own, others) = rest.split_at(end + 1);
        judged.extend(own.iter().map(|s| JudgedFile::source(s, Some(part))));
        rest = others;
    }
    judged.extend(rest.iter().map(|s| JudgedFile::source(s, None)));
    judged.push(JudgedFile::bytes(&policy.path, &policy.digest));
    let layers = policy.layers.iter();
    judged.extend(layers.map(|l| JudgedFile::bytes(&l.path, &l.digest)));
    let about = About {
        subjects: &decision.subjects,
        sources: &decision.sources,
        judged: decision
            .protection
            .changed_paths_head
            .as_deref()
            .map(|c| c.trim().to_ascii_lowercase()),
        parents: &decision.protection.changed_paths_parents,
        listed: decision.protection.changed_paths_base.is_none(),
        uncommitted: decision.evidence.iter().any(|e| e.uncommitted),
    };
    let binds = build_binds(opts, &judged, &about)?;

    let protection = &decision.protection;
    let integrity_skipped: Vec<&str> = [
        (!protection.policy_digest_pinned).then_some("policy digest not pinned"),
        (!protection.changed_paths_checked).then_some("changed paths not checked"),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut status = match decision.outcome {
        Outcome::Accept => "pass",
        Outcome::Block => "fail",
        Outcome::Escalate => "inconclusive",
    };
    let mut title = format!(
        "CodeProof gate: {} under policy {} v{}",
        decision.outcome.label().to_uppercase(),
        decision.policy.name,
        decision.policy.version
    );
    if let Some(why) = binds.not_now
        && status != binds.status(status)
    {
        status = binds.status(status);
        title.push_str(&format!(" (exported as inconclusive: {why})"));
    } else if status == "pass" && !integrity_skipped.is_empty() {
        status = "inconclusive";
        title.push_str(&format!(
            " (exported as inconclusive: {})",
            integrity_skipped.join(", ")
        ));
    }

    let checks: Vec<Value> = decision
        .rules
        .iter()
        .map(|r| {
            json!({
                "requirement": r.rule,
                "status": match r.outcome {
                    RuleOutcome::Satisfied => "pass",
                    RuleOutcome::Violated => "fail",
                    RuleOutcome::Unresolved => "inconclusive",
                },
                "evidence": r.matched_checks,
                "reasons": r.reasons,
            })
        })
        .collect();

    let mut limitations: Vec<String> = decision.warnings.clone();
    limitations.extend(binds.limitations);
    if !signature_verified {
        limitations.push(
            "the decision signature was not verified at export (no --verify-key); Intelligence OS does not verify it".into(),
        );
    }

    let mut detail = Map::new();
    detail.insert("spec".into(), json!(DETAIL_SPEC));
    let digest = bare_sha256(&decision.decision_digest).unwrap_or_default();
    detail.insert("run_id".into(), json!(digest));
    detail.insert(
        "generated_at".into(),
        json!(decision.decided_at.to_string()),
    );
    detail.insert("tool_version".into(), json!(decision.tool_version));
    detail.insert("schema_version".into(), json!(decision.schema_version));
    detail.insert("decision".into(), json!(decision.outcome.label()));
    detail.insert(
        "policy".into(),
        json!({
            "id": decision.policy.name,
            "version": decision.policy.version,
            "sha256": bare_sha256(&decision.policy.digest),
        }),
    );
    detail.insert(
        "subjects".into(),
        Value::Array(decision.subjects.iter().map(subject_detail).collect()),
    );
    detail.insert("checks".into(), Value::Array(checks));
    detail.insert(
        "protection".into(),
        serde_json::to_value(protection).context("serializing protection")?,
    );
    if !decision.reasons.is_empty() {
        detail.insert("reasons".into(), json!(decision.reasons));
    }
    detail.insert("decision_sha256".into(), json!(digest));
    if let Some(sig) = &decision.signature {
        detail.insert(
            "signature".into(),
            json!({
                "algorithm": sig.algorithm,
                "key_id": sig.key_id,
                "signature_hex": sig.signature_hex,
                "verified_at_export": signature_verified,
            }),
        );
    }
    if !binds.value.is_empty() {
        detail.insert("binds".into(), Value::Object(binds.value));
    }
    detail.insert("limitations".into(), json!(limitations));

    let env = Envelope {
        source: SOURCE.into(),
        subject,
        kind: "release_policy".into(),
        status: status.into(),
        title,
        detail: Value::Object(detail),
    };
    env.validate()?;
    Ok(env)
}

fn run_id(parts: &[&[u8]]) -> String {
    let mut all = Vec::new();
    for p in parts {
        all.extend_from_slice(&(p.len() as u64).to_le_bytes());
        all.extend_from_slice(p);
    }
    crate::accept::evidence::sha256_hex(&all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Envelope {
        Envelope {
            source: "codeproof".into(),
            subject: "svc".into(),
            kind: "verification".into(),
            status: "pass".into(),
            title: "ok".into(),
            detail: json!({}),
        }
    }

    #[test]
    fn bare_digest_strips_prefix_and_lowercases() {
        let hex = "AB".repeat(32);
        assert_eq!(bare_sha256(&format!("sha256:{hex}")), Some("ab".repeat(32)));
        assert_eq!(bare_sha256("sha512:abcd"), None);
        assert_eq!(bare_sha256("xyz"), None);
    }

    #[test]
    fn validate_rejects_bad_fields() {
        assert!(env().validate().is_ok());
        let mut e = env();
        e.status = "passed".into();
        assert!(e.validate().is_err());
        let mut e = env();
        e.kind = "Bad Kind".into();
        assert!(e.validate().is_err());
        let mut e = env();
        e.subject = "  ".into();
        assert!(e.validate().is_err());
        let mut e = env();
        e.detail = json!({"binds": {"files": {"/a": "sha256:00"}}});
        assert!(e.validate().is_err());
        let mut e = env();
        e.detail = json!([]);
        assert!(e.validate().is_err());
    }

    #[test]
    fn unknown_top_level_fields_are_rejected() {
        let raw = r#"{"source":"codeproof","subject":"s","kind":"k","status":"pass","title":"t","extra":1}"#;
        assert!(serde_json::from_str::<Envelope>(raw).is_err());
    }

    #[test]
    fn subjects_follow_conventions() {
        let s = |kind| Subject {
            kind,
            name: "x".into(),
            version: None,
            digest: None,
        };
        assert_eq!(
            subject_string(&s(SubjectKind::Software), None).unwrap(),
            "x"
        );
        assert_eq!(
            subject_string(&s(SubjectKind::Agent), None).unwrap(),
            "agent:x"
        );
        assert_eq!(
            subject_string(&s(SubjectKind::Model), Some("t")).unwrap(),
            "t/x"
        );
        assert!(subject_string(&s(SubjectKind::Model), None).is_err());
    }
}
