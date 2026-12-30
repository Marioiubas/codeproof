use crate::analyzer::{ScannedFile, collect_source_files};
use crate::config::CodeProofConfig;
use crate::model::{
    ArtifactManifest, ArtifactSignature, EnvironmentManifest, ExecutionMode, Verdict,
    VerificationReport,
};
use crate::paths::PathExt as _;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::NamedTempFile;

pub const AUTHENTICITY_UNSIGNED: &str = "unsigned_sha256_integrity_only";
pub const AUTHENTICITY_ED25519_SIGNED: &str = "ed25519_signed_sha256";

/// Result of verifying a saved `.codeproof/report.json` integrity digest, freshness, and optional Ed25519 signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofCheckResult {
    pub project_name: String,
    pub report_verdict: Verdict,
    pub proof_hash_valid: bool,
    pub source_tree_fresh: bool,
    pub config_fresh: bool,
    pub dependencies_fresh: bool,
    /// Every non-ignored input file is unchanged (v0.23). `None` when the
    /// report predates the input digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_fresh: Option<bool>,
    #[serde(default)]
    pub signature_present: bool,
    #[serde(default)]
    pub signature_valid: Option<bool>,
    pub expected_proof_hash: String,
    pub actual_proof_hash: String,
    pub recorded_source_hash: String,
    pub live_source_hash: String,
    pub authenticity_note: String,
}

/// Computes a deterministic SHA-256 digest over all scanned source files (`rel_path\0bytes`).
pub fn compute_source_tree_hash(files: &[ScannedFile]) -> String {
    let mut sorted: Vec<&ScannedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut hasher = Sha256::new();
    for file in sorted {
        hasher.update(file.rel_path.as_bytes());
        hasher.update([0u8]);
        hasher.update(file.source.as_bytes());
        hasher.update([0u8]);
    }
    hex::encode(hasher.finalize())
}

/// Computes a SHA-256 digest over the active `codeproof.toml` configuration (or `"default"`).
pub fn compute_config_digest(config_path: Option<&Path>) -> String {
    let mut hasher = Sha256::new();
    if let Some(p) = config_path
        && let Ok(bytes) = fs::read(p)
    {
        hasher.update(&bytes);
        return hex::encode(hasher.finalize());
    }
    hasher.update(b"default");
    hex::encode(hasher.finalize())
}

/// Computes a deterministic SHA-256 digest over dependency manifests and lockfiles present in `root`.
pub fn compute_dependency_digest(root: &Path) -> String {
    const DEP_FILES: &[&str] = &[
        "Cargo.lock",
        "Cargo.toml",
        "build.gradle",
        "build.gradle.kts",
        "go.mod",
        "go.sum",
        "package-lock.json",
        "package.json",
        "pnpm-lock.yaml",
        "poetry.lock",
        "pom.xml",
        "pyproject.toml",
        "requirements.txt",
        "yarn.lock",
    ];
    let mut hasher = Sha256::new();
    for rel in DEP_FILES {
        let p = root.join(rel);
        if let Ok(bytes) = fs::read(&p) {
            hasher.update(rel.as_bytes());
            hasher.update([0u8]);
            hasher.update(&bytes);
            hasher.update([0u8]);
        }
    }
    hex::encode(hasher.finalize())
}

/// Best-effort lookup of the full 40-character git HEAD commit hash.
pub fn current_git_commit(root: &Path) -> Option<String> {
    let output = crate::git::hardened_git(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Best-effort check for uncommitted working tree changes.
pub fn is_git_dirty(root: &Path) -> Option<bool> {
    crate::git::is_dirty(root)
}

/// Captures host toolchain and execution mode metadata into a deterministic fingerprint.
pub fn build_environment_manifest(execution_mode: ExecutionMode) -> EnvironmentManifest {
    build_environment_manifest_with_isolation(execution_mode, None, None)
}

/// Captures host toolchain, execution mode, and optional container isolation metadata into a fingerprint.
pub fn build_environment_manifest_with_isolation(
    execution_mode: ExecutionMode,
    container_runtime: Option<&str>,
    container_image: Option<&str>,
) -> EnvironmentManifest {
    let os = std::env::consts::OS.to_string();
    let arch = std::env::consts::ARCH.to_string();
    let tool_version = env!("CARGO_PKG_VERSION").to_string();
    let rustc_version = host_rustc_version(execution_mode);

    let mut hasher = Sha256::new();
    for part in [
        os.as_str(),
        arch.as_str(),
        tool_version.as_str(),
        rustc_version.as_deref().unwrap_or("none"),
        execution_mode.label(),
        container_runtime.unwrap_or("none"),
        container_image.unwrap_or("none"),
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    let fingerprint = hex::encode(hasher.finalize());

    EnvironmentManifest {
        os,
        arch,
        tool_version,
        rustc_version,
        execution_mode,
        container_runtime: container_runtime.map(str::to_string),
        container_image: container_image.map(str::to_string),
        fingerprint,
    }
}

/// The host's `rustc --version`, or `None` in static-only mode, which runs
/// no toolchain.
///
/// `rustc` is usually rustup's proxy, and a `rust-toolchain.toml` in the
/// working directory or above it can name a toolchain by path: run from an
/// untrusted repository, that file would choose the program (1.0.0-rc.2
/// audit). So it runs from the filesystem root, with only the variables
/// that say where the toolchain is.
fn host_rustc_version(mode: ExecutionMode) -> Option<String> {
    if mode == ExecutionMode::StaticOnly {
        return None;
    }
    let here = std::env::current_dir().ok()?;
    let mut cmd = Command::new("rustc");
    cmd.arg("--version")
        .current_dir(here.ancestors().last()?)
        .env_clear();
    for var in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SYSTEMROOT",
        "CARGO_HOME",
        "RUSTUP_HOME",
    ] {
        if let Some(v) = std::env::var_os(var) {
            cmd.env(var, v);
        }
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Builds the full reproducible `ArtifactManifest` for `root`.
pub fn build_artifact_manifest(
    root: &Path,
    config_path: Option<&Path>,
    source_tree_hash: &str,
    execution_mode: ExecutionMode,
) -> ArtifactManifest {
    build_artifact_manifest_with_isolation(
        root,
        config_path,
        source_tree_hash,
        execution_mode,
        None,
        None,
    )
}

/// Builds the full reproducible `ArtifactManifest` for `root` including optional container metadata.
pub fn build_artifact_manifest_with_isolation(
    root: &Path,
    config_path: Option<&Path>,
    source_tree_hash: &str,
    execution_mode: ExecutionMode,
    container_runtime: Option<&str>,
    container_image: Option<&str>,
) -> ArtifactManifest {
    let mut manifest = manifest_without_edits(
        root,
        config_path,
        source_tree_hash,
        execution_mode,
        container_runtime,
        container_image,
    );
    let edits = EditsBefore::read(root, config_path).edits;
    (manifest.uncommitted, manifest.uncommitted_digest) = named_edits(edits);
    manifest
}

/// The manifest, to which [`EditsBefore::add_to`] adds the edits.
pub(crate) fn manifest_without_edits(
    root: &Path,
    config_path: Option<&Path>,
    source_tree_hash: &str,
    execution_mode: ExecutionMode,
    container_runtime: Option<&str>,
    container_image: Option<&str>,
) -> ArtifactManifest {
    ArtifactManifest {
        source_tree_hash: source_tree_hash.to_string(),
        config_digest: compute_config_digest(config_path),
        dependency_digest: compute_dependency_digest(root),
        git_commit: current_git_commit(root),
        git_dirty: is_git_dirty(root),
        input_tree_digest: None,
        authenticity: AUTHENTICITY_UNSIGNED.to_string(),
        environment: build_environment_manifest_with_isolation(
            execution_mode,
            container_runtime,
            container_image,
        ),
        uncommitted: None,
        uncommitted_digest: None,
    }
}

/// The [`uncommitted_files`], each with its [`edit_state`]. None when git
/// cannot say.
type Edits = Option<Vec<(String, Option<FileState>)>>;

/// What was not in the commit before a run, and which commit that was.
pub(crate) struct EditsBefore {
    edits: Edits,
    head: Option<String>,
}

/// How the limitation begins that [`EditsBefore::add_to`] returns.
pub(crate) const HEAD_MOVED: &str = "HEAD moved while the tests ran";

impl EditsBefore {
    pub(crate) fn read(root: &Path, config_path: Option<&Path>) -> Self {
        let read = || {
            let top = crate::accept::gate::repo_toplevel(root).ok()?;
            let files = uncommitted_files(root, config_path)?;
            let with_state = files.into_iter().map(|f| {
                let state = edit_state(&top, &f);
                (f, state)
            });
            Some(with_state.collect())
        };
        Self {
            edits: read(),
            head: current_git_commit(root),
        }
    }

    /// Of `imported`, the files that were read as results of the run, those
    /// that are no input of it: they were as in the commit before it, or git
    /// does not track them, and they are no source. A pattern of `[project]
    /// results` alone says nothing: it can name any file (1.0.0-rc.14).
    pub(crate) fn only_written(
        &self,
        root: &Path,
        mut imported: BTreeSet<String>,
    ) -> BTreeSet<String> {
        let below = crate::git::top_and_prefix(root).map_or(String::new(), |(_, below)| below);
        let edits = self.edits.as_deref().unwrap_or_default();
        let edited: Vec<_> = edits.iter().map(|(f, _)| f.strip_prefix(&below)).collect();
        imported.retain(|f| !is_source(f) && !edited.contains(&Some(f)));
        imported
    }

    /// Adds to `manifest`, made after the run, what was edited before it and
    /// is not any more: the tests saw it, and a script that restores the tree
    /// at its end hid it (1.0.0-rc.14). `results`, of [`Self::only_written`],
    /// are left out. If the run left another commit checked out, which is the
    /// one that `manifest` names, what differs between the two was not in it
    /// either; that is returned as a limitation.
    pub(crate) fn add_to(
        self,
        manifest: &mut ArtifactManifest,
        root: &Path,
        config_path: Option<&Path>,
        results: &BTreeSet<String>,
    ) -> Option<String> {
        let after = Self::read(root, config_path).edits;
        let moved = (self.head != manifest.git_commit).then(|| {
            let (top, _) = crate::git::top_and_prefix(root)?;
            let commits = (self.head.as_deref()?, manifest.git_commit.as_deref()?);
            crate::git::differ_between(&top, commits).ok()
        });
        let is_in = |list: &[(String, _)], name: &str| list.iter().any(|(f, _)| f == name);
        let edits = self.edits.zip(after).map(|(before, mut after)| {
            let below = crate::git::top_and_prefix(root).map(|(_, below)| below);
            let below = below.unwrap_or_default();
            after.retain(|(f, _)| {
                let in_project = f.strip_prefix(&below);
                !in_project.is_some_and(|f| results.contains(f))
            });
            let gone = before.into_iter().filter(|(f, _)| !is_in(&after, f));
            let gone: Vec<_> = gone.collect();
            after.extend(gone);
            after
        });
        let edits = match &moved {
            None => edits,
            Some(files) => edits.zip(files.as_ref()).map(|(mut edits, files)| {
                let more = files.iter().filter(|f| !is_in(&edits, f));
                let more: Vec<_> = more.map(|f| (f.clone(), None)).collect();
                edits.extend(more);
                edits
            }),
        };
        if edits.as_ref().is_none_or(|e| !e.is_empty()) && manifest.git_dirty == Some(false) {
            manifest.git_dirty = edits.as_ref().map(|_| true);
        }
        (manifest.uncommitted, manifest.uncommitted_digest) = named_edits(edits);
        let differs = moved.is_some_and(|files| files.is_none_or(|f| !f.is_empty()));
        let name = |c: Option<&str>| c.unwrap_or("no commit").to_string();
        differs.then(|| {
            format!(
                "{HEAD_MOVED}, from {} to {}: the report names the latter, and what differs between the two counts as uncommitted. Let the test script leave HEAD where it is",
                name(self.head.as_deref()),
                name(manifest.git_commit.as_deref())
            )
        })
    }
}

fn is_source(name: &str) -> bool {
    crate::language::Language::from_path(Path::new(name)).is_some()
}

/// The names of `edits` for a report, and the digest of all of them.
fn named_edits(edits: Edits) -> (Option<Vec<String>>, Option<String>) {
    let digest = edits.as_deref().filter(|e| !e.is_empty());
    let digest = digest.and_then(edits_digest);
    let names = |e: Vec<(String, _)>| e.into_iter().map(|(f, _)| f).take(MAX_UNCOMMITTED);
    (edits.map(|e| names(e).collect()), digest)
}

/// How many of its uncommitted files a report names.
const MAX_UNCOMMITTED: usize = 20;

/// [`ArtifactManifest::uncommitted`], all of them, as paths from the top of
/// the work tree. Reports, policies and other output that lies untracked in
/// the tree are not part of what was judged, nor is source that the project
/// excludes: packages, generated code.
pub(crate) fn uncommitted_files(root: &Path, config_path: Option<&Path>) -> Option<Vec<String>> {
    let top = crate::accept::gate::repo_toplevel(root).ok()?;
    let mut out = crate::git::tracked_edits(&top).ok()?;
    let globs = |patterns: &[String]| crate::analyzer::build_exclude_globset(patterns).ok();
    let built_in = globs(&crate::config::default_excludes())?;
    let config = CodeProofConfig::load(root, config_path).ok();
    let own = config.and_then(|(c, _)| globs(&c.project.exclude));
    // The project's patterns are relative to its root.
    let root = root.canonical().ok()?;
    let below = root.strip_prefix(top.canonical().ok()?).ok()?;
    let below = match crate::paths::to_slash(below) {
        at if at.is_empty() => at,
        at => at + "/",
    };
    let excluded = |path: &str| {
        let in_project = path.strip_prefix(&below);
        built_in.is_match(path)
            || in_project.is_some_and(|p| {
                built_in.is_match(p) || own.as_ref().is_some_and(|own| own.is_match(p))
            })
    };
    let untracked = crate::git::untracked_files(&top).ok()?;
    out.extend(
        untracked
            .into_iter()
            .filter(|path| is_source(path) && !excluded(path)),
    );
    Some(out)
}

/// The content of `rel`, a path from `top`, the top of a work tree. None when
/// it cannot be read.
fn edit_state(top: &Path, rel: &str) -> Option<FileState> {
    let path = top.join(rel);
    match file_state(&path) {
        // A name that is not UTF-8 was not kept as it is.
        _ if rel.contains(char::REPLACEMENT_CHARACTER) => None,
        Some((b"U:", _)) => None,
        Some(state) => Some(state),
        // A submodule at another commit.
        None if crate::git::is_own_work_tree(&path) => {
            let head = crate::git::hardened_git_in_submodule(&path)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())?;
            Some((b"M:", head.stdout))
        }
        None => None,
    }
}

/// Digest of files with their content. None when one could not be read.
fn edits_digest(edits: &[(String, Option<FileState>)]) -> Option<String> {
    let mut h = Sha256::new();
    for (rel, state) in edits {
        let (kind, value) = state.as_ref()?;
        h.update(kind);
        h.update(rel.as_bytes());
        h.update([0u8]);
        h.update(value);
        h.update([0u8]);
    }
    Some(hex::encode(h.finalize()))
}

/// The uncommitted files that a report names, when they are still there with
/// the content they had. The tree is then the commit with the same changes,
/// whatever else was written into it since.
pub(crate) fn still_uncommitted(
    root: &Path,
    named: &[String],
    digest: &str,
) -> Option<Vec<String>> {
    // A report does not name more than so many.
    let files = if named.len() < MAX_UNCOMMITTED {
        named.to_vec()
    } else {
        uncommitted_files(root, None)?
    };
    let top = crate::accept::gate::repo_toplevel(root).ok()?;
    let edits = files.iter().map(|f| (f.clone(), edit_state(&top, f)));
    let edits: Vec<_> = edits.collect();
    (edits_digest(&edits)? == digest).then_some(files)
}

/// The files of the project at `src` that its tests may read, relative to
/// it: everything git tracks, and everything else that no ignore pattern
/// and no built-in exclude covers (`target/`, caches). `.git/` and
/// `.codeproof/` are left out even when tracked: CodeProof writes there.
///
/// Names are kept as they are. A lossy copy of a name that is not UTF-8
/// names no file, so the file's content would go unread (1.0.0-rc.3 audit).
pub fn project_files(src: &Path) -> Result<Vec<PathBuf>> {
    files_below(src, true)
}

/// [`project_files`], or, without `git`, those that are found where git
/// cannot be run or refuses the repository.
fn files_below(src: &Path, git: bool) -> Result<Vec<PathBuf>> {
    use std::collections::{BTreeMap, BTreeSet};
    let excludes = crate::analyzer::build_exclude_globset(&crate::config::default_excludes())?;
    // Keyed by the bytes of the `/`-separated name: the digest's order.
    let mut paths: BTreeMap<Vec<u8>, PathBuf> = BTreeMap::new();
    let walker = ignore::WalkBuilder::new(src)
        .hidden(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .build();
    for entry in walker.flatten() {
        if entry
            .file_type()
            .is_some_and(|t| t.is_file() || t.is_symlink())
            && let Ok(rel) = entry.path().strip_prefix(src)
            && !rel.as_os_str().is_empty()
        {
            paths.insert(slash_bytes(rel), rel.to_path_buf());
        }
    }
    let on_disk: BTreeSet<String> = utf8_names(&paths);
    let mut tracked = std::collections::HashSet::new();
    if git {
        for rel in crate::git::unignored_files(src) {
            paths.insert(slash_bytes(&rel), rel);
        }
        for rel in crate::git::tracked_files(src).files() {
            tracked.insert(slash_bytes(rel));
            paths.insert(slash_bytes(rel), rel.clone());
        }
    }
    // On a case-insensitive filesystem git can list `A.rs` and `a.rs` while
    // only one is on disk, and both names would read that one file: keep
    // the spelling on disk, so the file is hashed once.
    if crate::paths::CASE_INSENSITIVE_DEFAULT_FS {
        let kept = crate::paths::resolve_case_collisions(&utf8_names(&paths), &on_disk);
        paths.retain(|k, _| std::str::from_utf8(k).map_or(true, |k| kept.contains(k)));
    }
    paths.retain(|key, rel| {
        let own = rel
            .components()
            .any(|c| c.as_os_str() == ".codeproof" || c.as_os_str() == ".git");
        let covered = excludes.is_match(String::from_utf8_lossy(key).as_ref());
        !(covered && (own || !tracked.contains(key)))
    });
    Ok(paths.into_values().collect())
}

/// `rel` with `/` between its parts, as bytes that keep every name apart.
fn slash_bytes(rel: &Path) -> Vec<u8> {
    let bytes = rel.as_os_str().as_encoded_bytes();
    if cfg!(windows) {
        let slash = |b: &u8| if *b == b'\\' { b'/' } else { *b };
        bytes.iter().map(slash).collect()
    } else {
        bytes.to_vec()
    }
}

fn utf8_names(
    paths: &std::collections::BTreeMap<Vec<u8>, PathBuf>,
) -> std::collections::BTreeSet<String> {
    paths
        .keys()
        .filter_map(|k| String::from_utf8(k.clone()).ok())
        .collect()
}

/// Digest of every file in [`project_files`] with its content, or its
/// target for a symlink. Unlike the source tree hash it covers test data,
/// fixtures, build configuration and every other file the tests could read;
/// it is the same set the mutation sandbox copies.
pub fn input_tree_digest(src: &Path) -> Result<String> {
    Ok(states_digest(&input_states(src)?, |_| true))
}

/// The files that the tests may read, as they are before a run.
pub(crate) struct InputsBefore(Vec<InputState>);

impl InputsBefore {
    pub(crate) fn read(root: &Path) -> Result<Self> {
        Ok(Self(input_states(root)?))
    }

    /// The [`input_tree_digest`] of then, without those of `results`, of
    /// [`EditsBefore::only_written`], that are not as they were: what a run
    /// writes is no input of it, and the next one writes something else.
    pub(crate) fn digest(&self, root: &Path, results: &BTreeSet<String>) -> String {
        let is = |name: &[u8]| file_state(&root.join(crate::git::exact_os_string(name)?));
        let written = self.0.iter().filter(|(name, was)| {
            // Only of these is a file read again.
            results.contains(String::from_utf8_lossy(name).as_ref())
                && is(name).as_ref() != Some(was)
        });
        let written: std::collections::HashSet<&[u8]> =
            written.map(|(name, _)| name.as_slice()).collect();
        states_digest(&self.0, |name| !written.contains(name))
    }
}

/// A file by the bytes of its name, and [`file_state`] of it.
type InputState = (Vec<u8>, FileState);

/// What [`file_state`] says of a file.
type FileState = (&'static [u8; 2], Vec<u8>);

fn input_states(src: &Path) -> Result<Vec<InputState>> {
    let states = project_files(src)?.into_iter().filter_map(|rel| {
        // Submodule work trees and other directories are not files.
        Some((slash_bytes(&rel), file_state(&src.join(&rel))?))
    });
    Ok(states.collect())
}

fn states_digest(states: &[InputState], counts: impl Fn(&[u8]) -> bool) -> String {
    let mut h = Sha256::new();
    for (name, (kind, value)) in states.iter().filter(|(name, _)| counts(name)) {
        h.update(kind);
        h.update(name);
        h.update([0u8]);
        h.update(value);
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

/// How the files that the tests may read compare with those that a report
/// recorded ([`compare_inputs`]).
pub(crate) enum Inputs {
    NotRecorded,
    /// They are not seen to be the same. Those that git does not track, the
    /// one written last first.
    Differ(Vec<String>),
    Same {
        /// Source files that git does not track may be here beside them.
        more: bool,
        /// Files that git tracks and that were not recorded.
        unrecorded: Vec<String>,
    },
}

/// Compares the files under `root` with `recorded`, the
/// [`input_tree_digest`] in the report at `report`.
///
/// A digest of all files says only that something differs, and in an honest
/// run something does: the report itself was written into the tree, or other
/// results that git does not track. And a run that had no git did not know of
/// the tracked files that an ignore pattern names. So these are left out, and
/// what is left has to be the whole of what was recorded. Files that git does
/// not track can have been there before the run, and are written later than
/// those if they came after it: the ones written last are left out first.
/// So are edited files that git tracks and that hold test results: that the
/// rest is what was recorded shows that [`InputsBefore::digest`] left them out,
/// as it does with those that only the run wrote. The configuration here does
/// not say so: it is part of what is judged.
pub(crate) fn compare_inputs(root: &Path, recorded: Option<&str>, report: &Path) -> Result<Inputs> {
    use std::collections::{HashMap, HashSet};
    let Some(recorded) = recorded else {
        return Ok(Inputs::NotRecorded);
    };
    let states = input_states(root)?;
    if states_digest(&states, |_| true) == recorded {
        return Ok(Inputs::Same {
            more: false,
            unrecorded: vec![],
        });
    }
    let own = report.canonical().ok();
    let own = own.and_then(|r| Some(slash_bytes(r.strip_prefix(root).ok()?)));
    let is_own = |name: &[u8]| own.as_deref() == Some(name);
    let untracked: HashSet<Vec<u8>> = crate::git::top_and_prefix(root)
        .and_then(|(top, prefix)| {
            let files = crate::git::untracked_files(&top).ok()?;
            let here = files.iter().filter_map(|f| f.strip_prefix(&prefix));
            let mut found: HashSet<Vec<u8>> = here.map(|f| f.as_bytes().to_vec()).collect();
            let edited = crate::git::tracked_edits(&top).unwrap_or_default();
            let here = edited.iter().filter_map(|f| f.strip_prefix(&prefix));
            let is_result =
                |f: &&str| !is_source(f) && crate::results_import::is_results_file(root, f);
            found.extend(here.filter(is_result).map(|f| f.as_bytes().to_vec()));
            Some(found)
        })
        .unwrap_or_default();
    let written = |name: &[u8]| {
        let path = root.join(crate::git::exact_os_string(name)?);
        fs::symlink_metadata(path).ok()?.modified().ok()
    };
    let mut loose: Vec<_> = (states.iter().map(|(name, _)| name.as_slice()))
        .filter(|name| untracked.contains(*name) && !is_own(name))
        .map(|name| (std::cmp::Reverse(written(name)), name))
        .collect();
    loose.sort();
    // The place of each among them; those of one time have the same.
    let mut places: HashMap<&[u8], usize> = HashMap::new();
    let mut last = 0;
    for (i, (time, name)) in loose.iter().enumerate() {
        if i > 0 && *time != loose[i - 1].0 {
            last += 1;
        }
        places.insert(name, last);
    }
    let source = |name: &[u8]| is_source(&String::from_utf8_lossy(name));
    // How many of the times are left out, and whether source files are too.
    // Each try reads the digests of all files once more.
    let few = (MAX_COMPARED / states.len().max(1)).min(last);
    let mut tries = vec![(0, true), (usize::MAX, false), (usize::MAX, true)];
    tries.extend((1..=few).map(|n| (n, true)));
    let left_out = |(n, sources): (usize, bool), name: &[u8]| {
        is_own(name) || places.get(name).is_some_and(|p| *p < n) && (sources || !source(name))
    };
    let more = |tried| {
        let mut out = places.keys().filter(|name| left_out(tried, name));
        out.any(|name| source(name))
    };
    for tried in &tries {
        if states_digest(&states, |name| !left_out(*tried, name)) == recorded {
            return Ok(Inputs::Same {
                more: more(*tried),
                unrecorded: vec![],
            });
        }
    }
    let walked = files_below(root, false)?;
    let walked: HashSet<Vec<u8>> = walked.iter().map(|rel| slash_bytes(rel)).collect();
    if states.iter().any(|(name, _)| !walked.contains(name)) {
        for tried in &tries {
            let counts = |name: &[u8]| !left_out(*tried, name);
            if states_digest(&states, |name| walked.contains(name) && counts(name)) == recorded {
                let unknown = states.iter().map(|(name, _)| name);
                let unknown = unknown.filter(|n| !walked.contains(*n) && counts(n));
                let name = |n: &Vec<u8>| String::from_utf8_lossy(n).into_owned();
                return Ok(Inputs::Same {
                    more: more(*tried),
                    unrecorded: unknown.map(name).collect(),
                });
            }
        }
    }
    let name = |(_, name): &(_, &[u8])| String::from_utf8_lossy(name).into_owned();
    Ok(Inputs::Differ(loose.iter().map(name).collect()))
}

/// How many digests of files [`compare_inputs`] reads to find those that came
/// after the run, beside others that git does not track either.
const MAX_COMPARED: usize = 4_000_000;

/// What is at `path`, for a digest: a mark for its kind, and the digest of
/// a file's content or a link's target. None for a directory.
fn file_state(path: &Path) -> Option<FileState> {
    Some(match fs::symlink_metadata(path) {
        // Windows spells a link target with `\`; the digest uses `/`
        // so the same tree hashes the same on every platform.
        Ok(m) if m.file_type().is_symlink() => {
            let target = fs::read_link(path).unwrap_or_default();
            let target = if cfg!(windows) {
                crate::paths::to_slash(&target).into_bytes()
            } else {
                slash_bytes(&target)
            };
            (b"L:", target)
        }
        // A reserved device name reads as empty.
        Ok(m) if m.is_file() && crate::paths::is_reserved_on_this_platform(path) => {
            (b"F:", Sha256::digest(b"").to_vec())
        }
        Ok(m) if m.is_file() => match crate::paths::read(path) {
            Ok(bytes) => (b"F:", Sha256::digest(bytes).to_vec()),
            // Not the same as an empty file.
            Err(_) => (b"U:", Vec::new()),
        },
        Ok(_) => return None,
        // Tracked but deleted from the work tree.
        Err(_) => (b"D:", Vec::new()),
    })
}

/// Computes the canonical SHA-256 integrity digest of `report` without mutating it.
pub fn compute_canonical_proof_hash(report: &VerificationReport) -> Result<String> {
    let mut cloned = report.clone();
    cloned.proof_hash.clear();
    cloned.signature = None;
    let canonical =
        serde_json::to_vec(&cloned).context("Failed to serialize report for hashing")?;
    let mut hasher = Sha256::new();
    hasher.update(&canonical);
    Ok(hex::encode(hasher.finalize()))
}

/// Computes a deterministic 16-hex-char identifier from a PEM-encoded public key.
///
/// The identifier is a digest of the key's canonical PEM text, so another
/// spelling of the same key (CRLF line ends, other line lengths, text around
/// the block, another DER encoding) has the same id: ids are compared to
/// revoke keys and to keep a proposer from approving its own change
/// (1.0.0-rc.2 audit). OpenSSL, which checks the signatures, says which key
/// a file holds whenever it is not spelled the usual way.
pub fn compute_public_key_id(pem_bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(pem_bytes);
    let norm = if is_usual_ed25519_pem(&text) {
        text.trim().replace("\r\n", "\n")
    } else {
        openssl_pipe(&["pkey", "-pubin", "-pubout"], pem_bytes)
            .ok()
            .and_then(|out| canonical_public_pem(&String::from_utf8_lossy(&out)))
            .or_else(|| canonical_public_pem(&text))
            .unwrap_or_else(|| text.trim().to_string())
    };
    let mut hasher = Sha256::new();
    hasher.update(norm.as_bytes());
    let full = hex::encode(hasher.finalize());
    full[..16].to_string()
}

/// The id of the Ed25519 public key that `key` (one PEM block, or DER)
/// spells; `None` when it is none. [`compute_public_key_id`] has an id for
/// any bytes, one that no signature carries.
pub(crate) fn ed25519_key_id(key: &[u8]) -> Option<String> {
    let usual = is_usual_ed25519_pem(&String::from_utf8_lossy(key))
        || openssl_pipe(&["pkey", "-pubin", "-pubout"], key)
            .is_ok_and(|out| is_usual_ed25519_pem(&String::from_utf8_lossy(&out)));
    usual.then(|| compute_public_key_id(key))
}

/// Whether `text` is one Ed25519 `PUBLIC KEY` block exactly as OpenSSL
/// writes it, give or take the line ends: the fixed DER header, 32 bytes of
/// key, and no stray bits in the last base64 character.
fn is_usual_ed25519_pem(text: &str) -> bool {
    let mut lines = text.trim().lines();
    lines.next() == Some("-----BEGIN PUBLIC KEY-----")
        && lines.next().is_some_and(|b| {
            b.len() == 60
                && b.strip_prefix("MCowBQYDK2VwAyEA")
                    .and_then(|k| k.strip_suffix('='))
                    .is_some_and(|k| {
                        k.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
                            && k.ends_with([
                                'A', 'E', 'I', 'M', 'Q', 'U', 'Y', 'c', 'g', 'k', 'o', 's', 'w',
                                '0', '4', '8',
                            ])
                    })
        })
        && lines.next() == Some("-----END PUBLIC KEY-----")
        && lines.next().is_none()
}

/// The first `PUBLIC KEY` block as OpenSSL writes it: 64 base64 characters
/// a line, LF line ends.
fn canonical_public_pem(text: &str) -> Option<String> {
    const BEGIN: &str = "-----BEGIN PUBLIC KEY-----";
    const END: &str = "-----END PUBLIC KEY-----";
    let body = text.split_once(BEGIN)?.1.split_once(END)?.0;
    let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    if b64.is_empty()
        || !b64
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
    {
        return None;
    }
    let mut out = String::from(BEGIN);
    for line in b64.as_bytes().chunks(64) {
        out.push('\n');
        out.push_str(std::str::from_utf8(line).ok()?);
    }
    out.push('\n');
    out.push_str(END);
    Some(out)
}

/// Generates an Ed25519 private/public PEM keypair using OpenSSL inside `out_dir`.
/// Writes a private key to a new file, owner-only from the moment it exists
/// (mode 0600 on Unix; on Windows the file inherits the directory's ACL).
/// Refuses an existing file or link at `path` rather than writing through it.
pub fn write_private_key_file(path: &Path, pem: &[u8]) -> Result<()> {
    write_new_file(path, pem, 0o600)
}

/// Writes `bytes` to a file created new at `path` with `mode` on Unix, never
/// through an existing file or link.
fn write_new_file(path: &Path, bytes: &[u8], #[allow(unused_variables)] mode: u32) -> Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    let mut f = opts.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!(
                "{} already exists; remove it first (keygen never overwrites a key)",
                path.display()
            )
        } else {
            anyhow::Error::new(e).context(format!("Failed to create {}", path.display()))
        }
    })?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .with_context(|| format!("Failed to write {}", path.display()))
}

/// Runs `openssl` with `args`, feeding `stdin` to it, and returns its stdout.
fn openssl_pipe(args: &[&str], stdin: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("openssl")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to invoke `openssl {}`", args.join(" ")))?;
    let mut input = child.stdin.take().expect("stdin is piped");
    let fed = input.write_all(stdin);
    drop(input);
    let out = child
        .wait_with_output()
        .with_context(|| format!("Failed to run `openssl {}`", args.join(" ")))?;
    fed.with_context(|| format!("Failed to feed `openssl {}`", args.join(" ")))?;
    if !out.status.success() {
        anyhow::bail!(
            "`openssl {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

pub fn generate_ed25519_keypair(out_dir: &Path) -> Result<(PathBuf, PathBuf)> {
    fs::create_dir_all(out_dir).with_context(|| {
        format!(
            "Failed to create key output directory {}",
            out_dir.display()
        )
    })?;
    let priv_path = out_dir.join("codeproof-ed25519.pem");
    let pub_path = out_dir.join("codeproof-ed25519.pub.pem");
    for p in [&priv_path, &pub_path] {
        if fs::symlink_metadata(p).is_ok() {
            anyhow::bail!(
                "{} already exists; remove it first (keygen never overwrites a key)",
                p.display()
            );
        }
    }

    // Neither key touches the disk through a path openssl opens: openssl
    // prints the private key and derives the public key from it on stdin,
    // and both are written to files created new (the private key owner-only,
    // 0600 on Unix), never through an existing file or link. An existing key
    // is never overwritten, and a failure leaves no half-made pair behind.
    let private_pem = openssl_pipe(&["genpkey", "-algorithm", "ED25519"], &[])?;
    let public_pem = openssl_pipe(&["pkey", "-pubout"], &private_pem)?;
    write_private_key_file(&priv_path, &private_pem)?;
    if let Err(e) = write_new_file(&pub_path, &public_pem, 0o644) {
        let _ = fs::remove_file(&priv_path);
        return Err(e);
    }
    Ok((priv_path, pub_path))
}

/// Seals `report.proof_hash` and signs it with an Ed25519 private key PEM via OpenSSL.
pub fn sign_report_ed25519(report: &mut VerificationReport, private_key_path: &Path) -> Result<()> {
    let signer = crate::signer::SignerRef::parse(private_key_path)?;
    // Fail on an unusable key before changing the report.
    signer.public_key_pem()?;
    report.manifest.authenticity = AUTHENTICITY_ED25519_SIGNED.to_string();
    report.signature = None;
    seal_report(report)?;
    let (key_id, sig_bytes) = signer.sign(report.proof_hash.as_bytes())?;
    report.signature = Some(ArtifactSignature {
        algorithm: "ed25519".to_string(),
        key_id,
        signature_hex: hex::encode(&sig_bytes),
    });
    Ok(())
}

/// Computes and sets `report.proof_hash` over the canonical report payload.
pub fn seal_report(report: &mut VerificationReport) -> Result<()> {
    report.proof_hash = compute_canonical_proof_hash(report)?;
    Ok(())
}

/// Atomically writes `.codeproof/report.json` inside `root` and returns the written file path.
pub fn write_report_artifact(root: &Path, report: &VerificationReport) -> Result<PathBuf> {
    let dir = root.join(".codeproof");
    crate::output::refuse_planted_links(&dir.join("report.json"))?;
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create artifact directory {}", dir.display()))?;
    let path = dir.join("report.json");
    let json = serde_json::to_string_pretty(report)?;
    let mut tmp = NamedTempFile::new_in(&dir)
        .with_context(|| format!("Failed to create temp artifact in {}", dir.display()))?;
    tmp.write_all(json.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&path).map_err(|e| {
        anyhow::anyhow!("Failed to persist artifact {}: {}", path.display(), e.error)
    })?;
    Ok(path)
}

/// Verifies integrity digest (`proof_hash`), input freshness, and optional Ed25519 signature.
pub fn verify_proof_artifact(
    artifact_path: &Path,
    repo_root: &Path,
    config_path: Option<&Path>,
) -> Result<ProofCheckResult> {
    verify_proof_artifact_with_key(artifact_path, repo_root, config_path, None)
}

/// Verifies integrity digest, input freshness, and (when `verify_key` is provided) Ed25519 authenticity.
pub fn verify_proof_artifact_with_key(
    artifact_path: &Path,
    repo_root: &Path,
    config_path: Option<&Path>,
    verify_key: Option<&Path>,
) -> Result<ProofCheckResult> {
    let raw = fs::read_to_string(artifact_path)
        .with_context(|| format!("Failed to read proof artifact {}", artifact_path.display()))?;
    let report: VerificationReport = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid proof JSON in {}", artifact_path.display()))?;

    let actual_proof_hash = compute_canonical_proof_hash(&report)?;
    let unknown = crate::schemas::unsigned_part("verification-report", &raw)?;
    let proof_hash_valid = actual_proof_hash == report.proof_hash && unknown.is_none();

    let root = repo_root
        .canonical()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let live = compare_tree(
        &root,
        config_path,
        &report.source_tree_hash,
        &report.manifest.config_digest,
        report.manifest.input_tree_digest.as_deref(),
    )?;

    let live_dep_digest = compute_dependency_digest(&root);
    let dependencies_fresh = live_dep_digest == report.manifest.dependency_digest;

    let signature_present = report.signature.is_some();
    let signature_valid = match verify_key {
        None => None,
        Some(pub_key_path) => Some(verify_ed25519_signature(
            &report,
            proof_hash_valid,
            pub_key_path,
        )?),
    };

    let mut authenticity_note = match (signature_present, signature_valid) {
        (_, Some(true)) => format!(
            "Ed25519 signature verified against {} (key_id: {}).",
            verify_key.map(|p| p.display().to_string()).unwrap_or_default(),
            report
                .signature
                .as_ref()
                .map(|s| s.key_id.as_str())
                .unwrap_or("")
        ),
        (true, Some(false)) => "Ed25519 signature verification FAILED (tampered or mismatched key).".to_string(),
        (false, Some(false)) => "Artifact is unsigned; --verify-key requires a signed artifact.".to_string(),
        (true, None) => "Artifact contains an Ed25519 signature (pass --verify-key <PUB.pem> to verify cryptographically).".to_string(),
        (false, None) => "Unsigned SHA-256 digest verifies content integrity only, not cryptographic authenticity.".to_string(),
    };
    if let Some(why) = unknown {
        authenticity_note = format!("The report is not intact: {why}. {authenticity_note}");
    }

    Ok(ProofCheckResult {
        project_name: report.project_name,
        report_verdict: report.verdict,
        proof_hash_valid,
        source_tree_fresh: live.source_fresh,
        config_fresh: live.config_fresh,
        dependencies_fresh,
        inputs_fresh: live.inputs_fresh,
        signature_present,
        signature_valid,
        expected_proof_hash: report.proof_hash,
        actual_proof_hash,
        recorded_source_hash: report.source_tree_hash,
        live_source_hash: live.source_hash,
        authenticity_note,
    })
}

/// How the tree at a directory compares with one that was scanned.
pub(crate) struct TreeComparison {
    pub source_hash: String,
    pub source_fresh: bool,
    pub config_fresh: bool,
    /// None when no digest of the other inputs was recorded.
    pub inputs_fresh: Option<bool>,
}

/// The digests of the sources at `root` and of its configuration.
pub(crate) fn tree_digests(root: &Path, config_path: Option<&Path>) -> Result<(String, String)> {
    let (config, path) = CodeProofConfig::load(root, config_path)?;
    let files = collect_source_files(root, &config)?;
    Ok((
        compute_source_tree_hash(&files),
        compute_config_digest(path.as_deref()),
    ))
}

pub(crate) fn compare_tree(
    root: &Path,
    config_path: Option<&Path>,
    source_hash: &str,
    config_digest: &str,
    input_digest: Option<&str>,
) -> Result<TreeComparison> {
    let (live, live_config) = tree_digests(root, config_path)?;
    Ok(TreeComparison {
        source_fresh: live == source_hash,
        source_hash: live,
        config_fresh: live_config == config_digest,
        inputs_fresh: match input_digest {
            Some(recorded) => Some(input_tree_digest(root)? == recorded),
            None => None,
        },
    })
}

fn verify_ed25519_signature(
    report: &VerificationReport,
    proof_hash_valid: bool,
    pub_key_path: &Path,
) -> Result<bool> {
    if !pub_key_path.exists() {
        anyhow::bail!(
            "Verification public key not found: {}",
            pub_key_path.display()
        );
    }
    if !proof_hash_valid {
        return Ok(false);
    }
    let Some(ref sig) = report.signature else {
        return Ok(false);
    };
    if sig.algorithm != "ed25519" {
        return Ok(false);
    }
    let pub_pem = fs::read(pub_key_path)
        .with_context(|| format!("Failed to read public key {}", pub_key_path.display()))?;
    if compute_public_key_id(&pub_pem) != sig.key_id {
        return Ok(false);
    }
    let Ok(sig_bytes) = hex::decode(&sig.signature_hex) else {
        return Ok(false);
    };

    let mut msg_file = NamedTempFile::new()?;
    msg_file.write_all(report.proof_hash.as_bytes())?;
    msg_file.flush()?;
    let mut sig_file = NamedTempFile::new()?;
    sig_file.write_all(&sig_bytes)?;
    sig_file.flush()?;

    let verify_out = Command::new("openssl")
        .args(["pkeyutl", "-verify", "-pubin", "-inkey"])
        .arg(pub_key_path)
        .args(["-rawin", "-in"])
        .arg(msg_file.path())
        .arg("-sigfile")
        .arg(sig_file.path())
        .output()
        .context("Failed to run `openssl pkeyutl -verify`")?;
    Ok(verify_out.status.success())
}

/// Signs arbitrary bytes with an Ed25519 key: a private key PEM, or a
/// `pkcs11:` or `command:` reference (see [`crate::signer`]).
/// Returns `(key_id, signature_hex)`.
pub fn sign_message_ed25519(message: &[u8], private_key_path: &Path) -> Result<(String, String)> {
    let (key_id, sig) = crate::signer::SignerRef::parse(private_key_path)?.sign(message)?;
    Ok((key_id, hex::encode(sig)))
}

/// Verifies an Ed25519 signature over `message` against a public key PEM.
/// Returns false (not an error) when the key id or signature does not match.
pub fn verify_message_ed25519(
    message: &[u8],
    key_id: &str,
    signature_hex: &str,
    public_key_path: &Path,
) -> Result<bool> {
    let pub_pem = fs::read(public_key_path)
        .with_context(|| format!("Failed to read public key {}", public_key_path.display()))?;
    if compute_public_key_id(&pub_pem) != key_id {
        return Ok(false);
    }
    let Ok(sig_bytes) = hex::decode(signature_hex) else {
        return Ok(false);
    };
    let mut msg_file = NamedTempFile::new()?;
    msg_file.write_all(message)?;
    msg_file.flush()?;
    let mut sig_file = NamedTempFile::new()?;
    sig_file.write_all(&sig_bytes)?;
    sig_file.flush()?;
    let out = Command::new("openssl")
        .args(["pkeyutl", "-verify", "-pubin", "-inkey"])
        .arg(public_key_path)
        .args(["-rawin", "-in"])
        .arg(msg_file.path())
        .arg("-sigfile")
        .arg(sig_file.path())
        .output()
        .context("Failed to run `openssl pkeyutl -verify`")?;
    Ok(out.status.success())
}
