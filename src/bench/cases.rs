//! The on-disk accuracy corpus (`fixtures/bench`): labelled cases for every
//! rule, with provenance, scored by `bench --suite accuracy`.
//!
//! Layout: one directory per rule, `fixtures/bench/<RULE>/cases.toml`, which
//! lists that rule's cases. A case is either one source file analysed under a
//! path of its choosing (`file` + `path`), or a small project (`project`)
//! that runs through `verify`: its own `codeproof.toml`, test command and
//! coverage report, and optionally a `base/` tree the project is diffed
//! against. Project cases are how the runtime, coverage and diff rules
//! (CP010, CP011, CP014) are scored like the static ones.
//!
//! A `positive` case should make its rule fire; a `negative` case is a near
//! miss that should not. Either way every other rule that fires counts as a
//! false positive for that rule, except rules the case lists under `also`
//! (defects the labeller saw in real code besides the one under test), which
//! are not scored. Labels are written before the detector is run on a case.

use crate::language::Language;
use crate::model::FindingKind;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Licences under which an excerpt of a real repository may be copied into
/// the corpus, with its source recorded.
pub const ALLOWED_LICENSES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Unlicense",
];

/// Whether `expr` is an allowed licence, or an SPDX `OR` expression whose
/// every choice is allowed (`MIT OR Apache-2.0`). An `AND`, a `WITH` or
/// parentheses are refused: each would need its own reading.
pub fn license_allowed(expr: &str) -> bool {
    let parts: Vec<&str> = expr.split(" OR ").map(str::trim).collect();
    !expr.trim().is_empty() && parts.iter().all(|p| ALLOWED_LICENSES.contains(p))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    rule: String,
    #[serde(default, rename = "case")]
    cases: Vec<Entry>,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Label {
    Positive,
    Negative,
}

/// Where a case came from.
#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Written for the corpus by the CodeProof authors.
    Authored,
    /// An excerpt of a real repository, pinned to a commit.
    Real,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    label: Label,
    language: String,
    /// One source file, relative to the rule directory.
    file: Option<String>,
    /// The repository path `file` is analysed as (test detection reads it).
    path: Option<String>,
    /// A project directory, relative to the rule directory, holding `head/`
    /// and optionally `base/`.
    project: Option<String>,
    /// A coverage report inside the project, passed to `verify --coverage`.
    coverage: Option<String>,
    origin: Origin,
    /// Commit-pinned URL of the excerpt (required when `origin = "real"`).
    source: Option<String>,
    license: Option<String>,
    #[serde(default)]
    also: Vec<String>,
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    /// Held-out corpus only: who contributed the case.
    contributor: Option<String>,
    /// Held-out corpus only: the two independent labels.
    #[serde(default)]
    labels: Vec<IndependentLabel>,
    /// Held-out corpus only: who settled a disagreement (`label` is theirs).
    adjudicated_by: Option<String>,
}

/// One labeller's verdict on a held-out case, given without seeing the
/// other's or the detector's.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndependentLabel {
    by: String,
    label: Label,
}

/// The held-out corpus's own settings (`heldout.toml` at its root).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeldoutSettings {
    /// CodeProof's authors: a case they contributed or labelled is not
    /// held out, however it was written.
    authors: Vec<String>,
}

/// What the harness runs for a case.
#[derive(Debug, Clone)]
pub enum Subject {
    /// One file, analysed as `path`.
    File { path: String, source: String },
    /// A project run through `verify`.
    Project {
        head: PathBuf,
        base: Option<PathBuf>,
        coverage: Option<String>,
    },
}

/// One labelled case of the accuracy corpus.
#[derive(Debug, Clone)]
pub struct DiskCase {
    pub id: String,
    pub rule: FindingKind,
    pub positive: bool,
    pub language: Language,
    pub subject: Subject,
    pub origin: Origin,
    pub source: Option<String>,
    /// Rules not scored on this case.
    pub also: Vec<FindingKind>,
    /// Held-out corpus only: the contributor and the independent labels
    /// (labeller, positive?), in manifest order.
    pub contributor: Option<String>,
    pub labels: Vec<(String, bool)>,
}

fn kind_of(spec: &str) -> Option<FindingKind> {
    FindingKind::all()
        .iter()
        .copied()
        .find(|k| k.rule_id().eq_ignore_ascii_case(spec.trim()))
}

/// A commit-pinned URL: an https URL whose path (not its query or fragment)
/// names a 40-hex-digit commit, so the excerpt can be found again whatever
/// happens to the branch.
fn pinned(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let path = rest.split(['#', '?']).next().unwrap_or("");
    let mut parts = path.split('/');
    let host = parts.next().unwrap_or("");
    !host.is_empty()
        && parts.any(|part| part.len() == 40 && part.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Resolves a manifest path inside the rule's directory, refusing an
/// absolute path, `..`, or a symbolic link: a case reads only the corpus.
fn inside(rd: &Path, rel: &str, at: &str) -> Result<std::path::PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute()
        || p.components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        bail!("{at}: `{rel}` must be a relative path inside the rule's directory");
    }
    let full = rd.join(p);
    let mut cur = rd.to_path_buf();
    for c in p.components() {
        cur.push(c);
        if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("{at}: `{rel}` goes through a symbolic link");
        }
    }
    Ok(full)
}

/// Loads every case under `dir`, refusing a malformed or unpinned one: a
/// case the harness cannot trust is an error, never a silent skip.
pub fn load(dir: &Path) -> Result<Vec<DiskCase>> {
    load_with(dir, None)
}

/// A GitHub-style handle: letters, digits and `-`.
fn handle_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= 39 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Loads the held-out corpus in `dir` (`heldout.toml` plus one directory per
/// rule, in the accuracy corpus's format). Each case must name its
/// `contributor` and carry exactly two independent `labels` from two
/// different labellers, none of them a CodeProof author listed in
/// `heldout.toml`. When the labels disagree, `adjudicated_by` names who
/// settled it and `label` is the settled label; when they agree, `label`
/// must equal them.
pub fn load_heldout(dir: &Path) -> Result<Vec<DiskCase>> {
    let settings = dir.join("heldout.toml");
    let raw = std::fs::read_to_string(&settings).with_context(|| {
        format!(
            "held-out corpus {} has no readable heldout.toml",
            dir.display()
        )
    })?;
    let s: HeldoutSettings =
        toml::from_str(&raw).with_context(|| format!("Failed to parse {}", settings.display()))?;
    if s.authors.is_empty() || !s.authors.iter().all(|a| handle_ok(a)) {
        bail!(
            "{}: `authors` lists CodeProof's authors by handle (letters, digits, `-`)",
            settings.display()
        );
    }
    let authors: Vec<String> = s.authors.iter().map(|a| a.to_ascii_lowercase()).collect();
    load_with(dir, Some(&authors))
}

fn load_with(dir: &Path, heldout_authors: Option<&[String]>) -> Result<Vec<DiskCase>> {
    if !dir.is_dir() {
        bail!(
            "corpus {} not found: run `bench` from a CodeProof checkout, or pass --corpus DIR",
            dir.display()
        );
    }
    let mut rule_dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    rule_dirs.sort();
    let mut out = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for rd in rule_dirs {
        let mf = rd.join("cases.toml");
        if !mf.is_file() {
            bail!("{} has no cases.toml", rd.display());
        }
        let raw = std::fs::read_to_string(&mf)
            .with_context(|| format!("Failed to read {}", mf.display()))?;
        let m: Manifest =
            toml::from_str(&raw).with_context(|| format!("Failed to parse {}", mf.display()))?;
        let Some(rule) = kind_of(&m.rule) else {
            bail!("{}: unknown rule `{}`", mf.display(), m.rule);
        };
        let dir_name = rd.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !dir_name.eq_ignore_ascii_case(rule.rule_id()) {
            bail!(
                "{}: rule {} is in directory `{dir_name}`",
                mf.display(),
                rule.rule_id()
            );
        }
        for e in m.cases {
            let at = format!("{} case `{}`", mf.display(), e.id);
            if e.id.is_empty()
                || !e
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                bail!("{at}: an id is letters, digits, `.`, `_` and `-` only");
            }
            if !ids.insert(e.id.clone()) {
                bail!("{at}: duplicate id");
            }
            let Some(language) = super::parse_language_name(&e.language) else {
                if matches!(
                    e.language.to_ascii_lowercase().as_str(),
                    "kotlin" | "csharp" | "ruby"
                ) {
                    bail!(
                        "{at}: `{}` is not compiled into this build; the accuracy suite needs the default features",
                        e.language
                    );
                }
                bail!("{at}: unknown language `{}`", e.language);
            };
            match e.origin {
                Origin::Real => {
                    let src = e.source.as_deref().unwrap_or("");
                    if !pinned(src) {
                        bail!("{at}: a real case needs `source`, an https URL pinned to a commit");
                    }
                    let lic = e.license.as_deref().unwrap_or("");
                    if !license_allowed(lic) {
                        bail!(
                            "{at}: license `{lic}` is not one of {}, or an `OR` choice among them",
                            ALLOWED_LICENSES.join(", ")
                        );
                    }
                }
                Origin::Authored => {
                    if e.source.is_some() || e.license.is_some() {
                        bail!("{at}: an authored case has no `source` or `license`");
                    }
                }
            }
            let (contributor, labels) = independent_labels(&e, heldout_authors, &at)?;
            let mut also = Vec::new();
            for a in &e.also {
                let k = kind_of(a).ok_or_else(|| anyhow::anyhow!("{at}: unknown rule `{a}`"))?;
                if k == rule {
                    bail!("{at}: `also` cannot name the case's own rule");
                }
                also.push(k);
            }
            let subject = match (&e.file, &e.project) {
                (Some(f), None) => {
                    if e.coverage.is_some() {
                        bail!("{at}: `coverage` belongs to project cases");
                    }
                    let path = e
                        .path
                        .clone()
                        .ok_or_else(|| anyhow::anyhow!("{at}: a file case needs `path`"))?;
                    let fp = inside(&rd, f, &at)?;
                    let source = std::fs::read_to_string(&fp)
                        .with_context(|| format!("{at}: Failed to read {}", fp.display()))?;
                    Subject::File { path, source }
                }
                (None, Some(p)) => {
                    if e.path.is_some() {
                        bail!("{at}: `path` belongs to file cases");
                    }
                    let pd = inside(&rd, p, &at)?;
                    let head = pd.join("head");
                    if !head.is_dir() {
                        bail!("{at}: {} has no head/ directory", pd.display());
                    }
                    let base = pd.join("base");
                    Subject::Project {
                        head,
                        base: base.is_dir().then_some(base),
                        coverage: e.coverage.clone(),
                    }
                }
                _ => bail!("{at}: give exactly one of `file` or `project`"),
            };
            out.push(DiskCase {
                id: e.id,
                rule,
                positive: e.label == Label::Positive,
                language,
                subject,
                origin: e.origin,
                source: e.source,
                also,
                contributor,
                labels,
            });
        }
    }
    Ok(out)
}

/// A held-out case's contributor and its labellers' (handle, positive).
type Provenance = (Option<String>, Vec<(String, bool)>);

/// Checks a case's held-out fields: refused in the accuracy corpus,
/// required and independent of the authors in the held-out one.
fn independent_labels(
    e: &Entry,
    heldout_authors: Option<&[String]>,
    at: &str,
) -> Result<Provenance> {
    let Some(authors) = heldout_authors else {
        if e.contributor.is_some() || !e.labels.is_empty() || e.adjudicated_by.is_some() {
            bail!(
                "{at}: `contributor`, `labels` and `adjudicated_by` belong to the held-out corpus"
            );
        }
        return Ok((None, Vec::new()));
    };
    let is_author = |h: &str| authors.iter().any(|a| a.eq_ignore_ascii_case(h));
    let contributor = e
        .contributor
        .clone()
        .ok_or_else(|| anyhow::anyhow!("{at}: a held-out case names its `contributor`"))?;
    if !handle_ok(&contributor) {
        bail!("{at}: `contributor` is a handle (letters, digits, `-`)");
    }
    if is_author(&contributor) {
        bail!(
            "{at}: contributor `{contributor}` is a CodeProof author; held-out cases come from others"
        );
    }
    if e.labels.len() != 2 {
        bail!(
            "{at}: a held-out case has exactly two independent `labels`, found {}",
            e.labels.len()
        );
    }
    for l in &e.labels {
        if !handle_ok(&l.by) {
            bail!("{at}: a labeller is a handle (letters, digits, `-`)");
        }
        if is_author(&l.by) {
            bail!("{at}: labeller `{}` is a CodeProof author", l.by);
        }
    }
    if e.labels[0].by.eq_ignore_ascii_case(&e.labels[1].by) {
        bail!("{at}: the two labels must come from two different labellers");
    }
    if e.labels[0].label == e.labels[1].label {
        if e.label != e.labels[0].label {
            bail!("{at}: both labellers agree, so `label` must be theirs");
        }
        if e.adjudicated_by.is_some() {
            bail!("{at}: `adjudicated_by` is for a disagreement; the labellers agree");
        }
    } else {
        match e.adjudicated_by.as_deref() {
            Some(a) if is_author(a) => {
                bail!("{at}: adjudicator `{a}` is a CodeProof author")
            }
            Some(a) if e.labels.iter().any(|l| l.by.eq_ignore_ascii_case(a)) => {
                bail!(
                    "{at}: adjudicator `{a}` labelled this case; a third person settles a disagreement"
                )
            }
            Some(a) if handle_ok(a) && !is_author(a) => {}
            _ => bail!(
                "{at}: the labellers disagree; name who settled it in `adjudicated_by` (not an author)"
            ),
        }
    }
    let labels = e
        .labels
        .iter()
        .map(|l| (l.by.clone(), l.label == Label::Positive))
        .collect();
    Ok((Some(contributor), labels))
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dst = to.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            bail!(
                "{} is a symbolic link: a case's files must be in the corpus",
                entry.path().display()
            );
        }
        if ft.is_dir() {
            copy_tree(&entry.path(), &dst)?;
        } else {
            std::fs::copy(entry.path(), &dst)?;
        }
    }
    Ok(())
}

/// Runs git inside a case's temporary repository and nowhere else. The
/// hardened command drops `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`
/// (which would point it at another repository) and disables hooks; the
/// host's global and system configuration is not read either, so the result
/// does not depend on the machine the suite runs on.
fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let out = crate::git::hardened_git(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
        .args([
            "-c",
            "user.name=bench",
            "-c",
            "user.email=bench@codeproof.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .with_context(|| format!("Failed to run git {}", args.join(" ")))?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

/// Runs a project case through `verify` and returns the rules that fired.
/// With a `base/`, the base is committed and the head laid over it
/// uncommitted, so `--diff HEAD` sees exactly the head's changes.
pub fn run_project(
    head: &Path,
    base: Option<&Path>,
    coverage: Option<&str>,
) -> Result<Vec<FindingKind>> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("p");
    std::fs::create_dir_all(&root)?;
    // Always a repository of its own, so a `.gitignore` in a directory
    // enclosing the temporary directory (TMPDIR inside a checkout) never
    // hides the case's files.
    git(&root, &["init", "-q"])?;
    if let Some(base) = base {
        copy_tree(base, &root)?;
        git(&root, &["add", "-A"])?;
        git(&root, &["commit", "-q", "-m", "base"])?;
        // The head replaces the tree; .git stays.
        for entry in std::fs::read_dir(&root)? {
            let p = entry?.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                std::fs::remove_dir_all(&p)?;
            } else {
                std::fs::remove_file(&p)?;
            }
        }
    }
    copy_tree(head, &root)?;
    let mut opts = crate::verifier::VerifyOptions::for_path(root.clone());
    opts.use_cache = false;
    opts.write_artifact = false;
    opts.diff_ref = base.map(|_| "HEAD".to_string());
    opts.coverage_path = coverage.map(|c| root.join(c));
    // Hermetic: tests run only when the project names its `test_command`.
    // Otherwise `verify` would infer one from `go.mod` or `package.json`, and
    // the case's result would depend on the toolchains installed where the
    // suite runs (and ACCURACY.md would differ between machines).
    opts.run_tests = declares_test_command(&root);
    let report = crate::verifier::verify_project(&opts)?;
    let mut kinds: Vec<FindingKind> = Vec::new();
    for f in &report.findings {
        if !kinds.contains(&f.kind) {
            kinds.push(f.kind);
        }
    }
    Ok(kinds)
}

/// Whether the project's `codeproof.toml` sets `[project] test_command`.
fn declares_test_command(root: &Path) -> bool {
    std::fs::read_to_string(root.join("codeproof.toml"))
        .ok()
        .and_then(|raw| raw.parse::<toml::Table>().ok())
        .and_then(|t| t.get("project")?.get("test_command").cloned())
        .is_some()
}
