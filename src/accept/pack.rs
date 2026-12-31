//! Evaluation packs: shareable, signed bundles of benchmarks, agent
//! contracts and release policies, with provenance and licence metadata,
//! and a catalogue (index) to find and install them from.
//!
//! - A pack is a directory with `codeproof-pack.toml` and UTF-8 text files.
//!   `build` turns it into one bundle file (`codeproof-pack/1`) holding the
//!   manifest, every file and its SHA-256.
//! - `sign` attests the bundle's exact bytes for the purpose `pack`.
//! - `index` lists bundles in a catalogue (`codeproof-pack-index/1`), with
//!   each bundle's digest and signing key.
//! - `install` takes a pack from a catalogue (a local path or an `https://`
//!   URL) and refuses it unless the bundle matches the catalogue digest, its
//!   attestation verifies against a key the caller trusts, and its licence
//!   is one the caller allowed. Files go under `.codeproof/packs/` and the
//!   install is recorded in `codeproof.packs.lock`.
//! - `verify` re-checks installed packs and reports `pack.<name>.*` checks,
//!   so a release policy can require that an evaluation ran on an intact,
//!   signed benchmark.
//!
//! A signature shows who published the bytes, not that the benchmark is
//! good, representative or uncontaminated; `eval dataset` checks that.
//! Transport is not trusted: everything is checked by digest and signature
//! after download.

use crate::accept::attest::{self, Attestation};
use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub const BUNDLE_SCHEMA: &str = "codeproof-pack/1";
/// The `pack.toml` format version (`[pack].schema_version`, optional).
pub const MANIFEST_SCHEMA_VERSION: &str = "1";
pub const INDEX_SCHEMA: &str = "codeproof-pack-index/1";
pub const LOCK_SCHEMA: &str = "codeproof-packs-lock/1";
pub const PURPOSE: &str = "pack";
pub const MANIFEST: &str = "codeproof-pack.toml";
pub const LOCK_FILE: &str = "codeproof.packs.lock";
pub const INSTALL_DIR: &str = ".codeproof/packs";
pub const KINDS: &[&str] = &[
    "benchmark",
    "dataset",
    "contract",
    "policy",
    "rubric",
    "probe",
];
/// Largest bundle or index accepted.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackMeta {
    /// The manifest format's version (0.35). Absent means 1; any other
    /// major version is refused by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_version: Option<String>,
    pub name: String,
    pub version: String,
    pub kinds: Vec<String>,
    /// SPDX licence expression, e.g. `CC-BY-4.0` or `Apache-2.0`.
    pub licence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// Where the content came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// How it was collected or labelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collected: Option<String>,
    /// Corpora the content must not appear in (training data, prompts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclusions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub pack: PackMeta,
    #[serde(default)]
    pub provenance: Provenance,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    pub schema: String,
    pub manifest: Manifest,
    /// `sha256:` over `<sha256>  <path>` lines, sorted by path.
    pub content_digest: String,
    pub files: Vec<PackFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub name: String,
    pub version: String,
    pub kinds: Vec<String>,
    pub licence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Bundle location, relative to the index or an `https://` URL.
    pub bundle: String,
    /// `sha256:` of the bundle file's bytes.
    pub digest: String,
    /// Attestation location, relative to the index or an `https://` URL.
    pub attestation: String,
    pub publisher_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub packs: Vec<IndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockEntry {
    pub name: String,
    pub version: String,
    pub licence: String,
    pub digest: String,
    pub content_digest: String,
    pub publisher_key_id: String,
    pub source: String,
    pub installed_at: jiff::Timestamp,
    /// Installed path (relative to the project) → `sha256:` digest.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub schema: String,
    pub packs: Vec<LockEntry>,
}

// ---------------------------------------------------------------------------
// validation
// ---------------------------------------------------------------------------

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
}

fn valid_version(s: &str) -> bool {
    let core = s.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

/// A relative path with plain components only (no `..`, no root, no
/// backslashes), so extraction can never leave the install directory.
fn safe_rel(p: &str) -> bool {
    if p.is_empty() || p.contains('\\') || p.contains('\0') {
        return false;
    }
    // Judged the same on every platform: `C:x` is a plain name on Unix but
    // a drive-relative path on Windows. A reserved device name (`aux.rs`)
    // cannot be written as a file on Windows.
    if !crate::paths::is_portable_relative(p)
        || (cfg!(windows) && crate::paths::has_reserved_windows_component(p))
    {
        return false;
    }
    Path::new(p)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
}

impl Manifest {
    pub fn validate(&self) -> Result<()> {
        let m = &self.pack;
        if let Some(v) = &m.schema_version
            && v.trim().split('.').next() != Some(MANIFEST_SCHEMA_VERSION)
        {
            bail!(
                "[pack].schema_version {v:?} is not supported: this CodeProof reads pack manifest schema version {MANIFEST_SCHEMA_VERSION}"
            );
        }
        if !valid_name(&m.name) {
            bail!(
                "pack name {:?} must be lowercase letters, digits and '-'",
                m.name
            );
        }
        if !valid_version(&m.version) {
            bail!("pack version {:?} must be MAJOR.MINOR.PATCH", m.version);
        }
        if m.licence.trim().is_empty() {
            bail!("a pack must state its licence (an SPDX expression)");
        }
        if m.kinds.is_empty() {
            bail!("a pack must list its kinds: {}", KINDS.join(", "));
        }
        for k in &m.kinds {
            if !KINDS.contains(&k.as_str()) {
                bail!("unknown pack kind {k:?}; kinds are {}", KINDS.join(", "));
            }
        }
        Ok(())
    }
}

fn content_digest(files: &[PackFile]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| format!("{}  {}\n", f.sha256.trim_start_matches("sha256:"), f.path))
        .collect();
    lines.sort();
    format!("sha256:{}", sha256_hex(lines.concat().as_bytes()))
}

impl Bundle {
    /// Checks the schema, manifest, paths and every file digest.
    pub fn validate(&self) -> Result<()> {
        if self.schema != BUNDLE_SCHEMA {
            bail!("unsupported pack schema {:?}", self.schema);
        }
        self.manifest.validate()?;
        let mut seen = BTreeSet::new();
        for f in &self.files {
            if !safe_rel(&f.path) {
                bail!("pack file path {:?} is not a plain relative path", f.path);
            }
            if !seen.insert(f.path.clone()) {
                bail!("pack file {:?} appears twice", f.path);
            }
            let d = format!("sha256:{}", sha256_hex(f.text.as_bytes()));
            if d != f.sha256 || f.size != f.text.len() as u64 {
                bail!("pack file {:?} does not match its recorded digest", f.path);
            }
        }
        if content_digest(&self.files) != self.content_digest {
            bail!("the pack's content digest does not match its files");
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// build, sign, index
// ---------------------------------------------------------------------------

/// Builds a bundle from a pack directory: the manifest plus every regular,
/// non-hidden file under it (UTF-8 text only).
pub fn build(dir: &Path) -> Result<Bundle> {
    let mpath = dir.join(MANIFEST);
    let text = std::fs::read_to_string(&mpath)
        .with_context(|| format!("Failed to read {}", mpath.display()))?;
    let manifest: Manifest = toml::from_str(&text)
        .with_context(|| format!("{} is not a pack manifest", mpath.display()))?;
    manifest.validate()?;
    let mut files = Vec::new();
    let walker = ignore::WalkBuilder::new(dir)
        .hidden(true)
        .git_ignore(false)
        .git_exclude(false)
        .git_global(false)
        .ignore(false)
        .follow_links(false)
        .build();
    for entry in walker {
        let entry = entry?;
        let ft = entry.file_type();
        if ft.is_some_and(|t| t.is_symlink()) {
            bail!(
                "{} is a symlink; packs hold regular files only",
                entry.path().display()
            );
        }
        if !ft.is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(dir)?
            .to_string_lossy()
            .replace('\\', "/");
        if rel == MANIFEST || rel.ends_with(".att.json") {
            continue;
        }
        let bytes = std::fs::read(entry.path())?;
        let text = String::from_utf8(bytes)
            .with_context(|| format!("{rel} is not UTF-8 text; packs hold text files only"))?;
        files.push(PackFile {
            sha256: format!("sha256:{}", sha256_hex(text.as_bytes())),
            size: text.len() as u64,
            path: rel,
            text,
        });
    }
    if files.is_empty() {
        bail!("the pack has no files besides its manifest");
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let bundle = Bundle {
        schema: BUNDLE_SCHEMA.into(),
        content_digest: content_digest(&files),
        manifest,
        files,
    };
    bundle.validate()?;
    Ok(bundle)
}

pub fn bundle_file_name(b: &Bundle) -> String {
    format!(
        "{}-{}.cpack.json",
        b.manifest.pack.name, b.manifest.pack.version
    )
}

pub fn att_path(bundle: &Path) -> PathBuf {
    let mut s = bundle.as_os_str().to_owned();
    s.push(".att.json");
    PathBuf::from(s)
}

pub fn load_bundle_bytes(bytes: &[u8]) -> Result<Bundle> {
    let b: Bundle = serde_json::from_slice(bytes).context("not a CodeProof pack bundle")?;
    b.validate()?;
    Ok(b)
}

/// Builds a catalogue from the signed bundles in `dir`.
pub fn index(dir: &Path, name: Option<String>) -> Result<Index> {
    let mut packs = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".cpack.json"))
        .collect();
    entries.sort();
    for p in entries {
        let bytes = std::fs::read(&p)?;
        let b = load_bundle_bytes(&bytes).with_context(|| format!("{}", p.display()))?;
        let ap = att_path(&p);
        if !ap.exists() {
            bail!("{} is not signed (no {})", p.display(), ap.display());
        }
        let att = attest::load(&ap)?;
        if att.purpose != PURPOSE {
            bail!(
                "{} is attested for {:?}, not {PURPOSE:?}",
                p.display(),
                att.purpose
            );
        }
        let digest = format!("sha256:{}", sha256_hex(&bytes));
        if att.file_digest != digest {
            bail!("{} does not match its attestation", p.display());
        }
        let rel = |q: &Path| q.file_name().unwrap().to_string_lossy().into_owned();
        packs.push(IndexEntry {
            name: b.manifest.pack.name.clone(),
            version: b.manifest.pack.version.clone(),
            kinds: b.manifest.pack.kinds.clone(),
            licence: b.manifest.pack.licence.clone(),
            summary: b.manifest.pack.summary.clone(),
            bundle: rel(&p),
            digest,
            attestation: rel(&ap),
            publisher_key_id: att.key_id.clone(),
            publisher: att.signer.clone(),
        });
    }
    let mut seen = BTreeSet::new();
    for e in &packs {
        if !seen.insert((e.name.clone(), e.version.clone())) {
            bail!(
                "{} {} appears twice in {}",
                e.name,
                e.version,
                dir.display()
            );
        }
    }
    Ok(Index {
        schema: INDEX_SCHEMA.into(),
        name,
        packs,
    })
}

// ---------------------------------------------------------------------------
// fetching
// ---------------------------------------------------------------------------

fn is_url(s: &str) -> bool {
    s.starts_with("https://")
}

/// Reads a local file or an `https://` URL (through `curl`, https only,
/// size-capped). Plain `http://` and other schemes are refused.
/// No message shows a password in it.
pub fn fetch(location: &str) -> Result<Vec<u8>> {
    let shown = super::shown_url(location);
    if is_url(location) {
        let out = super::curl(location)
            .args([
                "--proto",
                "=https",
                "--tlsv1.2",
                "-fsSL",
                "--max-filesize",
                &MAX_BYTES.to_string(),
                "--max-time",
                "120",
                "--",
                location,
            ])
            .output()
            .context("could not run curl to fetch an https location")?;
        if !out.status.success() {
            bail!(
                "fetching {shown} failed: {}",
                String::from_utf8_lossy(&out.stderr)
                    .trim()
                    .replace(location, &shown)
            );
        }
        return Ok(out.stdout);
    }
    if location.contains("://") {
        bail!("only local paths and https:// URLs are supported, not {shown}");
    }
    let p = Path::new(location);
    let meta = std::fs::metadata(p).with_context(|| format!("{shown} not found"))?;
    if meta.len() > MAX_BYTES {
        bail!("{shown} is larger than {MAX_BYTES} bytes");
    }
    Ok(std::fs::read(p)?)
}

/// Resolves `rel` against the index location (a directory path or URL).
fn resolve(index_location: &str, rel: &str) -> Result<String> {
    if is_url(rel) {
        return Ok(rel.to_string());
    }
    if rel.contains("://") {
        bail!("unsupported location {}", super::shown_url(rel));
    }
    if !safe_rel(rel) {
        bail!("index entry location {rel:?} must be a plain relative path or an https:// URL");
    }
    if is_url(index_location) {
        let base = index_location
            .rsplit_once('/')
            .map(|(b, _)| b)
            .unwrap_or(index_location);
        return Ok(format!("{base}/{rel}"));
    }
    let base = Path::new(index_location)
        .parent()
        .unwrap_or_else(|| Path::new("."));
    Ok(base.join(rel).to_string_lossy().into_owned())
}

pub fn load_index(location: &str) -> Result<Index> {
    let bytes = fetch(location)?;
    let shown = super::shown_url(location);
    let idx: Index =
        serde_json::from_slice(&bytes).with_context(|| format!("{shown} is not a pack index"))?;
    if idx.schema != INDEX_SCHEMA {
        bail!("{shown}: unsupported index schema {:?}", idx.schema);
    }
    Ok(idx)
}

/// Entries whose name, summary or kinds contain `query` (case ignored).
pub fn search<'a>(idx: &'a Index, query: Option<&str>) -> Vec<&'a IndexEntry> {
    let q = query.map(str::to_lowercase);
    idx.packs
        .iter()
        .filter(|e| match &q {
            None => true,
            Some(q) => {
                e.name.contains(q.as_str())
                    || e.summary
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(q.as_str()))
                    || e.kinds.iter().any(|k| k == q)
            }
        })
        .collect()
}

fn version_key(v: &str) -> (Vec<u64>, bool) {
    let core = v.split(['-', '+']).next().unwrap_or("");
    (
        core.split('.').map(|p| p.parse().unwrap_or(0)).collect(),
        // A pre-release sorts below its release.
        !v.contains('-'),
    )
}

/// Picks `name` or `name@version`; without a version, the newest release.
pub fn select<'a>(idx: &'a Index, spec: &str) -> Result<&'a IndexEntry> {
    let (name, version) = match spec.split_once('@') {
        Some((n, v)) => (n, Some(v)),
        None => (spec, None),
    };
    let mut matching: Vec<&IndexEntry> = idx
        .packs
        .iter()
        .filter(|e| e.name == name && version.is_none_or(|v| e.version == v))
        .collect();
    if version.is_none() {
        matching.retain(|e| !e.version.contains('-'));
    }
    matching.sort_by_key(|e| version_key(&e.version));
    matching
        .pop()
        .with_context(|| format!("no pack {spec} in the index"))
}

// ---------------------------------------------------------------------------
// trust, install, verify
// ---------------------------------------------------------------------------

/// Public keys the caller trusts, by key id.
pub fn trusted_keys(paths: &[PathBuf]) -> Result<BTreeMap<String, PathBuf>> {
    let mut out = BTreeMap::new();
    for p in paths {
        let files: Vec<PathBuf> = if p.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(p)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|f| f.extension().is_some_and(|x| x == "pem"))
                .collect();
            v.sort();
            v
        } else {
            vec![p.clone()]
        };
        for f in files {
            let pem =
                std::fs::read(&f).with_context(|| format!("Failed to read {}", f.display()))?;
            if !String::from_utf8_lossy(&pem).contains("PUBLIC KEY") {
                bail!("{} is not a public key PEM", f.display());
            }
            out.insert(super::keys::public_key_id(&f)?, f);
        }
    }
    Ok(out)
}

/// Licence policy: the pack's SPDX expression must be in `allowed`
/// (compared case-insensitively), unless `any` is set.
#[derive(Debug, Clone, Default)]
pub struct LicencePolicy {
    pub allowed: BTreeSet<String>,
    pub any: bool,
}

impl LicencePolicy {
    pub fn permits(&self, licence: &str) -> bool {
        self.any
            || self
                .allowed
                .iter()
                .any(|a| a.eq_ignore_ascii_case(licence.trim()))
    }
}

fn verify_attestation(
    bundle_bytes: &[u8],
    att: &Attestation,
    trusted: &BTreeMap<String, PathBuf>,
) -> Result<std::result::Result<PathBuf, String>> {
    let Some(key) = trusted.get(&att.key_id) else {
        return Ok(Err(format!(
            "signed by key {}, which is not among the trusted keys",
            att.key_id
        )));
    };
    let tmp = tempfile::NamedTempFile::new()?;
    std::fs::write(tmp.path(), bundle_bytes)?;
    Ok(match attest::verify(att, tmp.path(), PURPOSE, key)? {
        Ok(()) => Ok(key.clone()),
        Err(why) => Err(why),
    })
}

pub fn load_lock(root: &Path) -> Result<Lock> {
    let p = root.join(LOCK_FILE);
    if !p.exists() {
        return Ok(Lock {
            schema: LOCK_SCHEMA.into(),
            packs: vec![],
        });
    }
    // To open a pipe waits for a writer.
    if !std::fs::metadata(&p)?.is_file() {
        bail!("{} is not a regular file", p.display());
    }
    let l: Lock = serde_json::from_str(&std::fs::read_to_string(&p)?)
        .with_context(|| format!("{} is not a packs lock", p.display()))?;
    if l.schema != LOCK_SCHEMA {
        bail!("{}: unsupported schema {:?}", p.display(), l.schema);
    }
    Ok(l)
}

fn save_lock(root: &Path, lock: &Lock) -> Result<()> {
    let p = root.join(LOCK_FILE);
    crate::output::write_file(&p, format!("{}\n", serde_json::to_string_pretty(lock)?))
}

pub fn pack_dir(root: &Path, name: &str, version: &str) -> PathBuf {
    root.join(INSTALL_DIR).join(name).join(version)
}

#[derive(Debug)]
pub struct Installed {
    pub entry: LockEntry,
    pub dir: PathBuf,
}

/// The newest version of the pack that `installed` is of, if the project has
/// a newer one. An index that leaves out a release gives an old one for the
/// newest.
pub fn newer_installed(root: &Path, installed: &LockEntry) -> Result<Option<String>> {
    let lock = load_lock(root)?;
    let newest = lock
        .packs
        .into_iter()
        .filter(|p| p.name == installed.name)
        .max_by_key(|p| version_key(&p.version));
    let newer = newest.filter(|p| version_key(&p.version) > version_key(&installed.version));
    Ok(newer.map(|p| p.version))
}

/// Installs `spec` from the catalogue at `index_location` into `root`.
pub fn install(
    root: &Path,
    index_location: &str,
    spec: &str,
    trusted: &BTreeMap<String, PathBuf>,
    licences: &LicencePolicy,
) -> Result<Installed> {
    if trusted.is_empty() {
        bail!("no trusted publisher keys: pass --trust <public key or directory>");
    }
    let idx = load_index(index_location)?;
    let e = select(&idx, spec)?;
    if !licences.permits(&e.licence) {
        bail!(
            "{} {} is licensed {:?}, which is not allowed (add --allow-licence {:?} after reading its terms)",
            e.name,
            e.version,
            e.licence,
            e.licence
        );
    }
    if !trusted.contains_key(&e.publisher_key_id) {
        bail!(
            "{} {} is published with key {}, which is not trusted",
            e.name,
            e.version,
            e.publisher_key_id
        );
    }
    let bundle_loc = resolve(index_location, &e.bundle)?;
    let bytes = fetch(&bundle_loc)?;
    let digest = format!("sha256:{}", sha256_hex(&bytes));
    if digest != e.digest {
        bail!(
            "{bundle_loc} is {digest}, but the index lists {}; refusing it",
            e.digest
        );
    }
    let att: Attestation =
        serde_json::from_slice(&fetch(&resolve(index_location, &e.attestation)?)?)
            .context("the pack's attestation is not valid JSON")?;
    if att.key_id != e.publisher_key_id {
        bail!("the attestation's key does not match the index's publisher key");
    }
    if let Err(why) = verify_attestation(&bytes, &att, trusted)? {
        bail!("{} {}: {why}", e.name, e.version);
    }
    let b = load_bundle_bytes(&bytes)?;
    let m = &b.manifest.pack;
    if m.name != e.name || m.version != e.version || m.licence != e.licence {
        bail!("the bundle's manifest does not match its index entry");
    }

    let dir = pack_dir(root, &m.name, &m.version);
    // A committed link would send the pack's files, and the removal below,
    // to a place the repository chose.
    crate::output::refuse_planted_links(&dir.join(".bundle.cpack.json"))?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("Failed to replace {}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir)?;
    let mut files = BTreeMap::new();
    for f in &b.files {
        let target = dir.join(&f.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, &f.text)
            .with_context(|| format!("Failed to write {}", target.display()))?;
        let rel = target
            .strip_prefix(root)
            .unwrap_or(&target)
            .to_string_lossy()
            .replace('\\', "/");
        files.insert(rel, f.sha256.clone());
    }
    // The bundle and its attestation stay beside the files so `verify`
    // can re-check the signature later.
    std::fs::write(dir.join(".bundle.cpack.json"), &bytes)?;
    std::fs::write(
        dir.join(".bundle.cpack.json.att.json"),
        serde_json::to_vec_pretty(&att)?,
    )?;

    let entry = LockEntry {
        name: m.name.clone(),
        version: m.version.clone(),
        licence: m.licence.clone(),
        digest,
        content_digest: b.content_digest.clone(),
        publisher_key_id: att.key_id.clone(),
        source: bundle_loc,
        installed_at: jiff::Timestamp::now(),
        files,
    };
    let mut lock = load_lock(root)?;
    lock.packs
        .retain(|p| !(p.name == entry.name && p.version == entry.version));
    lock.packs.push(entry.clone());
    lock.packs.sort_by(|a, b| {
        (a.name.as_str(), version_key(&a.version)).cmp(&(b.name.as_str(), version_key(&b.version)))
    });
    save_lock(root, &lock)?;
    Ok(Installed { entry, dir })
}

/// Re-checks every installed pack: files intact, signature from a trusted
/// key, licence allowed. One check of each per pack.
///
/// The lock is a file of the repository that nothing signs. So what it names
/// is not opened unless it is a regular file in the directory of its pack,
/// reached through no link: the answer told whether any file of the host exists
/// and has a digest, or never came (1.0.0-rc.13 audit).
pub fn verify(
    root: &Path,
    trusted: &BTreeMap<String, PathBuf>,
    licences: Option<&LicencePolicy>,
) -> Result<AcceptanceReport> {
    let lock = load_lock(root)?;
    let packs = root.join(INSTALL_DIR);
    if packs.is_dir() && !crate::confined::is_confined_dir(root, &packs) {
        bail!(
            "{} is reached through a symbolic link, which is not followed: install the packs into a real directory",
            packs.display()
        );
    }
    let read = |path: &Path| crate::confined::read_confined(root, path, MAX_BYTES);
    let mut checks = Vec::new();
    for p in &lock.packs {
        let tag = format!("pack.{}@{}", p.name, p.version);

        // integrity
        let mut c = Check::new(
            format!("{tag}.integrity"),
            format!(
                "Pack {} {}: installed files match the bundle",
                p.name, p.version
            ),
            EvidenceKind::Static,
        )
        .attr("content_digest", p.content_digest.clone())
        .measure("files", p.files.len() as f64);
        if !valid_name(&p.name) || !valid_version(&p.version) {
            checks.push(c.verdict(CheckVerdict::Fail).reason(format!(
                "{LOCK_FILE} has a pack {:?} of version {:?}, which no pack can be: nothing of it was read; delete this entry from the lock, and install the pack that was meant",
                p.name, p.version
            )));
            continue;
        }
        let dir = pack_dir(root, &p.name, &p.version);
        let within = format!("{INSTALL_DIR}/{}/{}/", p.name, p.version);
        let mut bad = Vec::new();
        // With `/`, whichever system wrote the lock.
        let locked = p
            .files
            .iter()
            .map(|(rel, want)| (rel.replace('\\', "/"), want));
        let locked: BTreeMap<String, &String> = locked.collect();
        for (rel, want) in &locked {
            if !safe_rel(rel) || !rel.starts_with(&within) {
                bad.push(format!(
                    "{rel:?} is in the lock and not in the pack's directory: it was not read"
                ));
                continue;
            }
            match read(&root.join(rel)) {
                Ok(b) if format!("sha256:{}", sha256_hex(&b)) == **want => {}
                Ok(_) => bad.push(format!("{rel} changed")),
                Err(_) => bad.push(format!("{rel} is missing or no regular file")),
            }
        }
        let bundle_bytes = read(&dir.join(".bundle.cpack.json")).ok();
        match &bundle_bytes {
            Some(b) if format!("sha256:{}", sha256_hex(b)) == p.digest => {}
            Some(_) => bad.push("the stored bundle differs from the one installed".into()),
            None => bad.push("the stored bundle is missing".into()),
        }
        let att = read(&dir.join(".bundle.cpack.json.att.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Attestation>(&b).ok());
        let attested = match (&bundle_bytes, &att) {
            (Some(b), Some(a)) => Some(verify_attestation(b, a, trusted)?),
            _ => None,
        };
        // The lock is unsigned: its per-file digests only say what the
        // installer wrote down. The signed bundle says what the publisher
        // shipped, so every installed file is held to the bundle too
        // (v1.0.0-rc.1).
        let mut unsigned_baseline = None;
        let mut signed_licence = None;
        match bundle_bytes.as_deref().map(load_bundle_bytes) {
            None => {}
            Some(Err(e)) => bad.push(format!("the stored bundle does not load: {e:#}")),
            Some(Ok(b)) => {
                // The lock's name, version and licence are the installer's
                // word too: hold them to the signed manifest (1.0.0-rc.1
                // review), and judge the licence the publisher signed.
                let m = &b.manifest.pack;
                for (what, lock, signed) in [
                    ("name", &p.name, &m.name),
                    ("version", &p.version, &m.version),
                    ("licence", &p.licence, &m.licence),
                ] {
                    if lock != signed {
                        bad.push(format!(
                            "the lock's {what} {lock:?} disagrees with the signed bundle's {signed:?}"
                        ));
                    }
                }
                signed_licence = Some(m.licence.clone());
                let mut shipped = BTreeSet::new();
                for f in &b.files {
                    let target = dir.join(&f.path);
                    let rel = target
                        .strip_prefix(root)
                        .unwrap_or(&target)
                        .to_string_lossy()
                        .replace('\\', "/");
                    shipped.insert(rel.clone());
                    match read(&target) {
                        Ok(bytes) if format!("sha256:{}", sha256_hex(&bytes)) == f.sha256 => {}
                        Ok(_) => bad.push(format!("{rel} differs from the signed bundle")),
                        Err(_) => bad.push(format!(
                            "{rel} (in the signed bundle) is missing or no regular file"
                        )),
                    }
                    match locked.get(&rel) {
                        Some(d) if **d == f.sha256 => {}
                        Some(_) => bad.push(format!(
                            "the lock's digest for {rel} disagrees with the signed bundle"
                        )),
                        None => {
                            bad.push(format!("{rel} is in the signed bundle but not in the lock"))
                        }
                    }
                }
                for rel in locked.keys() {
                    if !shipped.contains(rel) {
                        bad.push(format!("{rel} is in the lock but not in the signed bundle"));
                    }
                }
                // The bundle was read, so `dir` is reached through no link.
                for rel in installed_files(&dir, root) {
                    if !shipped.contains(&rel) {
                        bad.push(format!("{rel} is installed but not in the signed bundle"));
                    }
                }
                if b.content_digest != p.content_digest {
                    bad.push("the lock's content digest disagrees with the signed bundle".into());
                }
                match &attested {
                    Some(Ok(_)) => {}
                    Some(Err(why)) => unsigned_baseline = Some(why.clone()),
                    None => {
                        unsigned_baseline =
                            Some("the stored attestation is missing or unreadable".into())
                    }
                }
            }
        }
        c = if !bad.is_empty() {
            let mut c = c.verdict(CheckVerdict::Fail);
            for r in bad.iter().take(5) {
                c = c.reason(r.clone());
            }
            c
        } else if let Some(why) = unsigned_baseline {
            c.verdict(CheckVerdict::Inconclusive).reason(format!(
                "the installed files match the stored bundle, but its attestation did not verify ({why}), so the bundle may not be what the publisher signed"
            ))
        } else {
            c.verdict(CheckVerdict::Pass)
        };
        checks.push(c);

        // signature
        let mut c = Check::new(
            format!("{tag}.signature"),
            format!(
                "Pack {} {}: signed by a trusted publisher",
                p.name, p.version
            ),
            EvidenceKind::Static,
        )
        .attr("publisher_key_id", p.publisher_key_id.clone());
        c = match attested {
            Some(Ok(_)) => c.verdict(CheckVerdict::Pass),
            Some(Err(why)) if trusted.is_empty() => c
                .verdict(CheckVerdict::Inconclusive)
                .reason(format!("no trusted keys were given ({why})")),
            Some(Err(why)) => c.verdict(CheckVerdict::Fail).reason(why),
            None => c
                .verdict(CheckVerdict::Fail)
                .reason("the stored bundle or attestation is missing or unreadable"),
        };
        checks.push(c);

        // licence: the one the publisher signed, when the bundle loads.
        let licence = signed_licence.unwrap_or_else(|| p.licence.clone());
        let c = Check::new(
            format!("{tag}.licence"),
            format!("Pack {} {}: licence allowed", p.name, p.version),
            EvidenceKind::Static,
        )
        .attr("licence", licence.clone());
        checks.push(match licences {
            None => c
                .verdict(CheckVerdict::Info)
                .reason("no licence allow-list was given"),
            Some(l) if l.permits(&licence) => c.verdict(CheckVerdict::Pass),
            Some(_) => c
                .verdict(CheckVerdict::Fail)
                .reason(format!("{licence:?} is not on the allow-list")),
        });
    }
    // The lock is unsigned, so an entry deleted from it must not take the
    // pack's failing check along (1.0.0-rc.2 audit).
    for (name, version) in installed_packs(root)? {
        if lock
            .packs
            .iter()
            .any(|p| p.name == name && p.version == version)
        {
            continue;
        }
        checks.push(
            Check::new(
                format!("pack.{name}@{version}.integrity"),
                format!("Pack {name} {version}: installed files match the bundle"),
                EvidenceKind::Static,
            )
            .verdict(CheckVerdict::Fail)
            .reason(format!(
                "{INSTALL_DIR}/{name}/{version} is installed but {LOCK_FILE} does not list it; reinstall the pack or delete the directory"
            )),
        );
    }
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Dataset,
            name: "installed-packs".into(),
            version: None,
            digest: None,
        },
        checks,
    );
    let lp = root.join(LOCK_FILE);
    if let Ok(b) = std::fs::read(&lp) {
        report.sources.push(SourceRef {
            kind: "packs-lock".into(),
            path: lp.to_string_lossy().into_owned(),
            digest: format!("sha256:{}", sha256_hex(&b)),
        });
    }
    report.limitations = vec![
        "A signature shows who published a pack, not that its benchmark is sound or uncontaminated"
            .into(),
        "Key ids identify keys, not organisations: trust only keys obtained out of band".into(),
    ];
    report.refresh_verdict();
    Ok(report)
}

/// The (name, version) of everything installed under [`INSTALL_DIR`],
/// whatever the lock says. A stray file there is listed as well.
fn installed_packs(root: &Path) -> Result<Vec<(String, String)>> {
    let entries = |dir: &Path| -> Result<Vec<(String, PathBuf)>> {
        let rd = match std::fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e).with_context(|| format!("Failed to list {}", dir.display())),
        };
        rd.map(|e| {
            let e = e.with_context(|| format!("Failed to list {}", dir.display()))?;
            Ok((e.file_name().to_string_lossy().into_owned(), e.path()))
        })
        .collect()
    };
    let mut out = Vec::new();
    for (name, dir) in entries(&root.join(INSTALL_DIR))? {
        // Not listed from where it leads, and not passed over.
        if dir.is_dir() && !crate::confined::is_confined_dir(root, &dir) {
            out.push((name, "(a symbolic link)".into()));
            continue;
        }
        for (version, _) in entries(&dir)? {
            out.push((name.clone(), version));
        }
    }
    out.sort();
    Ok(out)
}

/// Every regular file installed under `dir` (other than the stored bundle
/// and its attestation), relative to `root` with `/` separators.
fn installed_files(dir: &Path, root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                stack.push(path);
                continue;
            }
            if d == dir
                && matches!(
                    e.file_name().to_str(),
                    Some(".bundle.cpack.json" | ".bundle.cpack.json.att.json")
                )
            {
                continue;
            }
            out.push(
                path.strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    out.sort();
    out
}
