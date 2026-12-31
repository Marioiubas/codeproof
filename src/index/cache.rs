//! Warm reuse of the symbol index (v0.37).
//!
//! The index is a pure function of what each indexed file contributes to
//! it (its path, language, helpers and symbols) and of the few files
//! outside the scanned sources that resolution reads: `go.mod`,
//! `tsconfig.json` / `jsconfig.json` and `Cargo.toml`. A built index is
//! stored in the analysis cache under a digest of every file's
//! contribution, together with the digest of every such outside file that
//! resolution looked at (or its absence). A later scan whose contributions
//! digest the same, and whose outside files are unchanged, replays the
//! stored index instead of rebuilding it. Any other change is a miss.

use super::{Abstention, FileBindings, LanguageStats, SymbolIndex};
use crate::dataflow::defs::Verdict;
use crate::language::Language;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The largest outside file read during resolution.
const MAX_PROBE: u64 = 4 << 20;

/// The outside files resolution read, with the digest of what it saw.
#[derive(Debug, Default)]
pub struct Probes {
    seen: Mutex<BTreeMap<PathBuf, Option<String>>>,
}

fn digest_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The contents of `path` if it is a regular file of a sane size (a FIFO
/// or device is never opened).
fn read_regular(path: &Path) -> Option<String> {
    crate::earlier::read_text(path, MAX_PROBE)
}

impl Probes {
    /// Reads `path` and records what was seen (its digest, or that it was
    /// missing), so a stored index is replayed only while it is unchanged.
    pub fn read(&self, path: &Path) -> Option<String> {
        let text = read_regular(path);
        if let Ok(mut seen) = self.seen.lock() {
            seen.insert(
                path.to_path_buf(),
                text.as_ref().map(|t| digest_bytes(t.as_bytes())),
            );
        }
        text
    }

    fn into_list(self) -> Option<Vec<(String, Option<String>)>> {
        let seen = self.seen.into_inner().ok()?;
        seen.into_iter()
            .map(|(p, d)| Some((p.to_str()?.to_string(), d)))
            .collect()
    }
}

/// One indexed file's part of the key.
pub struct KeyPart<'a> {
    pub rel_path: &'a str,
    pub abs_path: &'a Path,
    pub language: Language,
    /// A requirement is about it.
    pub product: bool,
    pub placed: bool,
    /// Digest of what the file contributes (its helpers and symbols).
    pub contribution: &'a str,
}

/// Digest of one file's contribution to the index.
pub fn contribution_digest<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_vec(value).ok().map(|b| digest_bytes(&b))
}

/// The cache key of the index over `parts` (in file order).
pub fn index_key(parts: &[KeyPart<'_>]) -> String {
    let mut h = Sha256::new();
    let mut put = |s: &[u8]| {
        h.update((s.len() as u64).to_le_bytes());
        h.update(s);
    };
    for s in [
        "codeproof-index",
        env!("CARGO_PKG_VERSION"),
        crate::analysis_cache::RULESET_VERSION,
        crate::analysis_cache::binary_fingerprint().unwrap_or(""),
    ] {
        put(s.as_bytes());
    }
    for p in parts {
        put(p.rel_path.as_bytes());
        put(p.abs_path.as_os_str().as_encoded_bytes());
        put(p.language.display_name().as_bytes());
        put(&[u8::from(p.product) | u8::from(p.placed) << 1]);
        put(p.contribution.as_bytes());
    }
    hex::encode(h.finalize())
}

/// Where a call is, and what it was judged.
type Judged = ((u32, u32), Verdict);

/// What is stored: the index and the outside files it depends on.
#[derive(Serialize, Deserialize)]
struct Stored {
    probes: Vec<(String, Option<String>)>,
    bindings: BTreeMap<String, FileBindings>,
    imports: BTreeMap<String, BTreeSet<String>>,
    stats: BTreeMap<String, LanguageStats>,
    abstentions: Vec<Abstention>,
    /// By file: where a call is, and its verdict.
    verdicts: BTreeMap<String, Vec<Judged>>,
    #[serde(default)]
    splits: BTreeMap<String, crate::dataflow::nearest::Splits>,
    test_code: BTreeSet<String>,
}

/// Language-family names live for the whole process; a stored index names
/// them as strings.
fn intern(name: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let Ok(mut names) = NAMES.lock() else {
        return Box::leak(name.to_string().into_boxed_str());
    };
    if let Some(n) = names.get(name) {
        return n;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(leaked);
    leaked
}

/// The stored index under `key`, if one is stored, intact, and every
/// outside file it read is unchanged.
pub fn load(cache: &crate::analysis_cache::AnalysisCache, key: &str) -> Option<SymbolIndex> {
    let stored: Stored = cache.get_kind("index", key)?;
    for (path, digest) in &stored.probes {
        let now = read_regular(Path::new(path)).map(|t| digest_bytes(t.as_bytes()));
        if &now != digest {
            return None;
        }
    }
    Some(SymbolIndex {
        bindings: stored.bindings,
        imports: stored.imports,
        stats: stored
            .stats
            .into_iter()
            .map(|(k, v)| (intern(&k), v))
            .collect(),
        abstentions: stored.abstentions,
        verdicts: stored
            .verdicts
            .into_iter()
            .map(|(f, v)| (f, v.into_iter().collect()))
            .collect(),
        splits: stored.splits,
        test_code: stored.test_code,
        // Only what works the verdicts out needs it.
        rust: Default::default(),
    })
}

/// Stores `ix`, built with `probes`, under `key`. Best effort.
pub fn store(
    cache: &crate::analysis_cache::AnalysisCache,
    key: &str,
    ix: &SymbolIndex,
    probes: Probes,
) {
    let Some(probes) = probes.into_list() else {
        return;
    };
    let stored = Stored {
        probes,
        bindings: ix.bindings.clone(),
        imports: ix.imports.clone(),
        stats: ix
            .stats
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
        abstentions: ix.abstentions.clone(),
        verdicts: ix
            .verdicts
            .iter()
            .map(|(f, v)| (f.clone(), v.iter().map(|(k, v)| (*k, v.clone())).collect()))
            .collect(),
        splits: ix.splits.clone(),
        test_code: ix.test_code.clone(),
    };
    cache.put_kind("index", key, &stored);
}

/// How the index of one scan was obtained.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexTiming {
    /// True when a stored index was replayed.
    pub reused: bool,
    /// Time spent on the index (keying, loading or building, storing).
    pub micros: u64,
}
