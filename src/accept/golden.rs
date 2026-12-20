//! Golden datasets: reference suites locked by SHA-256.
//!
//! `codeproof golden lock` records the digest of each reference file in a
//! lock file. `codeproof golden check` reports one `observed` check per
//! file: it passes when the digest matches and fails when the file changed
//! or is missing. A file next to the locked ones that is not in the lock is
//! not checked; lock it to cover it.
//!
//! The lock alone does not stop anyone from re-locking a changed set. Put
//! the lock file and the datasets under the release policy's
//! `[protect].paths`: the gate then blocks a change to either unless a
//! separate key signs an approval for exactly that change.

use crate::accept::evidence::{
    AcceptanceReport, Check, CheckVerdict, EvidenceKind, SourceRef, Subject, SubjectKind,
    sha256_hex,
};
use crate::paths::PathExt as _;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path};

pub const LOCK_SCHEMA: &str = "codeproof-golden/1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GoldenLock {
    pub schema: String,
    pub name: String,
    /// Path relative to the lock file's directory → lowercase SHA-256.
    pub files: BTreeMap<String, String>,
}

fn rel_path(base: &Path, file: &Path) -> Result<String> {
    let abs = file
        .canonical()
        .with_context(|| format!("{} not found", file.display()))?;
    let rel = abs
        .strip_prefix(base)
        .with_context(|| format!("{} is outside {}", file.display(), base.display()))?;
    let s = rel
        .to_str()
        .with_context(|| format!("{} is not UTF-8", rel.display()))?;
    Ok(s.replace('\\', "/"))
}

/// Locks `files` (which must sit under the lock file's directory).
pub fn lock(lock_path: &Path, name: &str, files: &[&Path]) -> Result<GoldenLock> {
    if files.is_empty() {
        bail!("nothing to lock");
    }
    let dir = lock_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonical()?;
    let mut map = BTreeMap::new();
    for f in files {
        let bytes = std::fs::read(f).with_context(|| format!("Failed to read {}", f.display()))?;
        map.insert(rel_path(&dir, f)?, sha256_hex(&bytes));
    }
    Ok(GoldenLock {
        schema: LOCK_SCHEMA.into(),
        name: name.into(),
        files: map,
    })
}

pub fn check(lock_path: &Path) -> Result<AcceptanceReport> {
    let raw = std::fs::read(lock_path)
        .with_context(|| format!("Failed to read {}", lock_path.display()))?;
    let lock: GoldenLock = serde_json::from_slice(&raw)
        .with_context(|| format!("{} is not a golden lock", lock_path.display()))?;
    if lock.schema != LOCK_SCHEMA {
        bail!("golden lock schema {} is not {LOCK_SCHEMA}", lock.schema);
    }
    let dir = lock_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut checks = Vec::new();
    for (rel, want) in &lock.files {
        let p = Path::new(rel);
        let c = Check::new(
            format!("golden.{}.{}", lock.name, rel),
            format!("Golden file `{rel}` matches its lock"),
            EvidenceKind::Observed,
        )
        .attr("expected_sha256", want.clone());
        if p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
            checks.push(
                c.verdict(CheckVerdict::Fail)
                    .reason("the lock names a path outside its directory"),
            );
            continue;
        }
        let c = match std::fs::read(dir.join(p)) {
            Err(_) => c.verdict(CheckVerdict::Fail).reason("the file is missing"),
            Ok(bytes) => {
                let got = sha256_hex(&bytes);
                if &got == want {
                    c.verdict(CheckVerdict::Pass).attr("actual_sha256", got)
                } else {
                    c.verdict(CheckVerdict::Fail)
                        .attr("actual_sha256", got)
                        .reason("the file changed since it was locked")
                }
            }
        };
        checks.push(c);
    }
    let mut report = AcceptanceReport::new(
        Subject {
            kind: SubjectKind::Dataset,
            name: lock.name.clone(),
            version: None,
            digest: Some(format!("sha256:{}", sha256_hex(&raw))),
        },
        checks,
    );
    report.sources.push(SourceRef {
        kind: "golden-lock".into(),
        path: lock_path.to_string_lossy().into_owned(),
        digest: format!("sha256:{}", sha256_hex(&raw)),
    });
    report.limitations = vec![
        "A lock shows the files are unchanged since locking; protect the lock with the gate's [protect].paths so re-locking needs a signed approval".into(),
    ];
    report.refresh_verdict();
    Ok(report)
}
