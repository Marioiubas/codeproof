//! Per-file analysis cache.
//!
//! A file's analysis is a pure function of its path, language and content,
//! the helpers it can see from the rest of its package, the repository's
//! TS/JS helper exports (for TS/JS files), and the analyzer itself. The
//! cache key is a SHA-256 digest over all of these plus the CodeProof
//! version and [`RULESET_VERSION`], so a cached analysis is replayed only
//! when every input matches. Entries live outside the repository, in the
//! user's cache directory, and carry their key and path, which are checked
//! on every read: a corrupted, truncated or misplaced entry is a miss.

use crate::analyzer::ScannedFile;
use crate::model::FileAnalysis;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Bumped whenever the analysis can change without a CodeProof version
/// change (for example a grammar update shipped in a patch build).
pub const RULESET_VERSION: &str = "2026-12-analysis-10";

/// Default cache directory: `$CODEPROOF_CACHE_DIR/analysis`,
/// `$XDG_CACHE_HOME/codeproof/analysis`, on Windows
/// `%LOCALAPPDATA%\codeproof\analysis`, or `~/.cache/codeproof/analysis`.
pub fn default_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("CODEPROOF_CACHE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .map(|p| p.join("codeproof"))
        })
        .or_else(|| {
            // Windows sets no `HOME` outside a Unix-like shell.
            std::env::var_os("LOCALAPPDATA")
                .filter(|_| cfg!(windows))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("codeproof"))
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|p| p.join(".cache").join("codeproof"))
        })?;
    Some(base.join("analysis"))
}

/// SHA-256 (hex) of a value's `Debug` form. Every type hashed this way is
/// built from ordered collections, so the form is deterministic.
pub fn digest_debug<T: std::fmt::Debug>(value: &T) -> String {
    hex::encode(Sha256::digest(format!("{value:?}").as_bytes()))
}

/// Fingerprint of the running executable, computed once: a digest of its
/// path, size, modification time and (on Unix) device and inode. Every
/// rebuild of CodeProof changes it, so an analysis is never replayed by a
/// different build than the one that produced it. It reads metadata only:
/// hashing the executable's bytes cost seconds per run on debug builds.
/// `None` when the executable cannot be inspected, and then the cache is
/// not used.
pub fn binary_fingerprint() -> Option<&'static str> {
    static FP: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FP.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let meta = fs::metadata(&exe).ok()?;
        let modified = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let mut h = Sha256::new();
        h.update(exe.to_string_lossy().as_bytes());
        h.update(meta.len().to_le_bytes());
        h.update(modified.to_le_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            h.update(meta.dev().to_le_bytes());
            h.update(meta.ino().to_le_bytes());
        }
        // Metadata alone can collide for rebuilt binaries with normalized
        // timestamps (reproducible or container builds), so the first and
        // last mebibyte of the executable are hashed too: cheap, and they
        // hold the headers and the symbol/section tables that change with
        // any code change.
        {
            use std::io::{Read, Seek, SeekFrom};
            const SAMPLE: u64 = 1 << 20;
            let mut f = fs::File::open(&exe).ok()?;
            let mut buf = Vec::new();
            (&mut f).take(SAMPLE).read_to_end(&mut buf).ok()?;
            if meta.len() > SAMPLE {
                f.seek(SeekFrom::Start(
                    meta.len().saturating_sub(SAMPLE).max(SAMPLE),
                ))
                .ok()?;
                f.take(SAMPLE).read_to_end(&mut buf).ok()?;
            }
            h.update(&buf);
        }
        Some(hex::encode(h.finalize()))
    })
    .as_deref()
}

/// The cache key for `file` given the digests of its package helpers and
/// (for TS/JS) of the repository's helper exports.
pub fn key(file: &ScannedFile, package_digest: &str, ts_digest: &str) -> String {
    let mut h = Sha256::new();
    for part in [
        "codeproof-analysis",
        env!("CARGO_PKG_VERSION"),
        RULESET_VERSION,
        binary_fingerprint().unwrap_or(""),
        file.language.display_name(),
        file.rel_path.as_str(),
        package_digest,
        ts_digest,
    ] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.update((file.source.len() as u64).to_le_bytes());
    h.update(file.source.as_bytes());
    hex::encode(h.finalize())
}

/// Builds whose cache directories are kept (see [`AnalysisCache::new`]).
pub const KEEP_BUILDS: usize = 3;

/// The largest cache entry that is read; larger files are misses.
const MAX_ENTRY: u64 = 64 << 20;

/// Touched whenever a build opens its directory.
const STAMP: &str = "last-used";

/// Removes all but the [`KEEP_BUILDS`] most recently used build
/// directories under `dir`. Only directories named like a fingerprint
/// prefix (16 hex digits) are ever removed.
fn prune_builds(dir: &Path) {
    // A symlinked cache directory is used but never pruned: deleting
    // through a link could remove directories outside the cache.
    if fs::symlink_metadata(dir).map_or(true, |m| !m.is_dir()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut builds: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.len() == 16
                && name.bytes().all(|b| b.is_ascii_hexdigit())
                && e.file_type().is_ok_and(|t| t.is_dir())
        })
        .map(|e| {
            let used = fs::metadata(e.path().join(STAMP))
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (used, e.path())
        })
        .collect();
    builds.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, old) in builds.into_iter().skip(KEEP_BUILDS) {
        let _ = fs::remove_dir_all(old);
    }
}

#[derive(Serialize, Deserialize)]
struct Entry<T> {
    key: String,
    value: T,
}

/// The cache key for what a file contributes to the package index (its
/// helpers and Python classes), which depends only on its language and
/// content.
pub fn extract_key(file: &ScannedFile) -> String {
    let mut h = Sha256::new();
    for part in [
        "codeproof-extract",
        env!("CARGO_PKG_VERSION"),
        RULESET_VERSION,
        binary_fingerprint().unwrap_or(""),
        file.language.display_name(),
    ] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.update((file.source.len() as u64).to_le_bytes());
    h.update(file.source.as_bytes());
    hex::encode(h.finalize())
}

/// A directory of cached per-file analyses.
#[derive(Debug, Clone)]
pub struct AnalysisCache {
    dir: PathBuf,
}

impl AnalysisCache {
    /// A cache in `dir`, or `None` when this build cannot fingerprint
    /// itself (see [`binary_fingerprint`]).
    ///
    /// Each build keeps its entries in its own subdirectory, named after its
    /// fingerprint; only the [`KEEP_BUILDS`] most recently used builds'
    /// directories are kept, so rebuilding never grows the cache without
    /// bound.
    pub fn new(dir: &Path) -> Option<Self> {
        let fp = binary_fingerprint()?;
        let build = dir.join(&fp[..16]);
        if fs::create_dir_all(&build).is_ok() {
            let _ = fs::write(build.join(STAMP), b"");
            prune_builds(dir);
        }
        Some(Self { dir: build })
    }

    /// Where the analysis stored under `key` lives (for tests and tools).
    #[doc(hidden)]
    pub fn path_of_entry(&self, key: &str) -> PathBuf {
        self.path("files", key)
    }

    fn path(&self, kind: &str, key: &str) -> PathBuf {
        self.dir
            .join(kind)
            .join(&key[..2])
            .join(format!("{key}.json"))
    }

    fn read<T: serde::de::DeserializeOwned>(&self, kind: &str, key: &str) -> Option<T> {
        if key.len() < 2 {
            return None;
        }
        let path = self.path(kind, key);
        // Only regular files are read (a FIFO or device would block or
        // never end), and never more than MAX_ENTRY bytes.
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_ENTRY {
            return None;
        }
        let mut bytes = Vec::new();
        {
            use std::io::Read;
            fs::File::open(&path)
                .ok()?
                .take(MAX_ENTRY + 1)
                .read_to_end(&mut bytes)
                .ok()?;
        }
        if bytes.len() as u64 > MAX_ENTRY {
            return None;
        }
        let entry: Entry<T> = serde_json::from_slice(&bytes).ok()?;
        (entry.key == key).then_some(entry.value)
    }

    /// Stores `value` under `key`. Best effort: a cache that cannot be
    /// written only costs speed, never correctness.
    fn write<T: Serialize>(&self, kind: &str, key: &str, value: &T) {
        if key.len() < 2 {
            return;
        }
        let path = self.path(kind, key);
        let Some(parent) = path.parent() else { return };
        if fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(bytes) = serde_json::to_vec(&Entry {
            key: key.to_string(),
            value,
        }) else {
            return;
        };
        // Write to a temporary file and rename it into place, so a reader
        // never sees a half-written entry.
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(parent)
            && tmp.write_all(&bytes).is_ok()
        {
            let _ = tmp.persist(&path);
        }
    }

    /// The cached analysis for `key`, if one is stored, intact, and for
    /// `rel_path`.
    pub fn get(&self, key: &str, rel_path: &str) -> Option<FileAnalysis> {
        self.read::<FileAnalysis>("files", key)
            .filter(|a| a.path == rel_path)
    }

    /// Stores a file's analysis.
    pub fn put(&self, key: &str, analysis: &FileAnalysis) {
        self.write("files", key, analysis);
    }

    /// The cached package-index contribution for `key`.
    pub fn get_extract<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.read("extract", key)
    }

    /// Stores a file's package-index contribution.
    pub fn put_extract<T: Serialize>(&self, key: &str, value: &T) {
        self.write("extract", key, value);
    }

    /// A cached repository-wide entry of `kind` (the symbol index).
    pub fn get_kind<T: serde::de::DeserializeOwned>(&self, kind: &str, key: &str) -> Option<T> {
        self.read(kind, key)
    }

    /// Stores a repository-wide entry of `kind`.
    pub fn put_kind<T: Serialize>(&self, kind: &str, key: &str, value: &T) {
        self.write(kind, key, value);
    }
}
