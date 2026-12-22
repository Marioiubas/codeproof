use crate::model::{Mutant, MutantStatus};
use crate::paths::PathExt as _;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const CACHE_SCHEMA_VERSION: &str = "0.4.0";

/// Cached outcome for a single mutant under a complete execution fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheEntry {
    pub status: MutantStatus,
    pub duration_ms: u64,
}

/// Content-addressed mutant execution cache, persisted atomically at [`default_cache_path`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutantCache {
    pub schema_version: String,
    pub entries: BTreeMap<String, CacheEntry>,
}

impl Default for MutantCache {
    fn default() -> Self {
        Self {
            schema_version: CACHE_SCHEMA_VERSION.to_string(),
            entries: BTreeMap::new(),
        }
    }
}

/// Default location of the mutant cache for the project at `root`.
///
/// The cache lives in the user's cache directory, never inside the repository:
/// a repository-supplied `.codeproof/cache.json` could otherwise pre-seed
/// "killed" results and fake a mutation score.
pub fn default_cache_path(root: &Path) -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            // Windows sets no `HOME` outside a Unix-like shell.
            std::env::var_os("LOCALAPPDATA")
                .filter(|_| cfg!(windows))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        })
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let canonical = root.canonical().unwrap_or_else(|_| root.to_path_buf());
    let digest = hex::encode(Sha256::digest(canonical.to_string_lossy().as_bytes()));
    base.join("codeproof")
        .join(&digest[..16])
        .join("mutants.json")
}

impl MutantCache {
    /// Loads a mutant cache from `path`, returning an empty cache if missing, corrupt,
    /// or written by an incompatible schema version.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(parsed) = serde_json::from_str::<MutantCache>(&raw) else {
            return Self::default();
        };
        if parsed.schema_version != CACHE_SCHEMA_VERSION {
            return Self::default();
        }
        parsed
    }

    /// Atomically persists the mutant cache via a temp file + rename in the parent directory.
    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create cache dir {}", parent.display()))?;

        let json = serde_json::to_string_pretty(self)?;
        let mut tmp = NamedTempFile::new_in(parent)
            .with_context(|| format!("Failed to create temp cache file in {}", parent.display()))?;
        tmp.write_all(json.as_bytes())?;
        tmp.flush()?;
        tmp.persist(path).map_err(|e| {
            anyhow::anyhow!("Failed to persist cache {}: {}", path.display(), e.error)
        })?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&CacheEntry> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: String, status: MutantStatus, duration_ms: u64) {
        if should_cache_status(status) {
            self.entries.insert(
                key,
                CacheEntry {
                    status,
                    duration_ms,
                },
            );
        }
    }
}

/// Only conclusive outcomes (`Killed` / `Survived`) are cached; transient timeouts,
/// compile errors, or infrastructure failures are never cached.
pub fn should_cache_status(status: MutantStatus) -> bool {
    matches!(status, MutantStatus::Killed | MutantStatus::Survived)
}

/// Computes a deterministic SHA-256 cache key incorporating source files, configuration,
/// dependency lockfiles/manifests, host environment fingerprint, and test command.
pub fn compute_mutant_cache_key(
    mutant: &Mutant,
    source_tree_hash: &str,
    config_digest: &str,
    dependency_digest: &str,
    env_fingerprint: &str,
    test_command: &str,
) -> String {
    let mut hasher = Sha256::new();
    for part in [
        // How an outcome is read from a run's output changes between versions.
        env!("CARGO_PKG_VERSION"),
        mutant.id.as_str(),
        mutant.original.as_str(),
        mutant.replacement.as_str(),
        source_tree_hash,
        config_digest,
        dependency_digest,
        env_fingerprint,
        test_command,
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mutant() -> Mutant {
        Mutant {
            id: "src/lib.rs:3:5:boundary_rel_ge_to_gt".to_string(),
            file: "src/lib.rs".to_string(),
            line: 3,
            column: 5,
            start_byte: 10,
            end_byte: 12,
            original: ">=".to_string(),
            replacement: ">".to_string(),
            operator: "boundary_rel_ge_to_gt".to_string(),
            description: "desc".to_string(),
        }
    }

    #[test]
    fn cache_key_invalidates_on_source_config_dep_env_or_command_change() {
        let m = sample_mutant();
        let base = compute_mutant_cache_key(&m, "src1", "cfg1", "dep1", "env1", "cargo test");
        assert_ne!(
            base,
            compute_mutant_cache_key(&m, "src2", "cfg1", "dep1", "env1", "cargo test")
        );
        assert_ne!(
            base,
            compute_mutant_cache_key(&m, "src1", "cfg2", "dep1", "env1", "cargo test")
        );
        assert_ne!(
            base,
            compute_mutant_cache_key(&m, "src1", "cfg1", "dep2", "env1", "cargo test")
        );
        assert_ne!(
            base,
            compute_mutant_cache_key(&m, "src1", "cfg1", "dep1", "env2", "cargo test")
        );
        assert_ne!(
            base,
            compute_mutant_cache_key(&m, "src1", "cfg1", "dep1", "env1", "cargo test --all")
        );
    }

    #[test]
    fn cache_skips_inconclusive_statuses_and_recovers_from_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".codeproof/cache.json");
        let mut cache = MutantCache::default();
        let key_killed = compute_mutant_cache_key(&sample_mutant(), "s", "c", "d", "e", "cmd");
        cache.insert(key_killed.clone(), MutantStatus::Killed, 42);
        cache.insert("timeout_key".into(), MutantStatus::Timeout, 5000);
        cache.insert("infra_key".into(), MutantStatus::InfraError, 10);
        cache.save(&path).unwrap();

        let reloaded = MutantCache::load(&path);
        assert!(reloaded.get(&key_killed).is_some());
        assert!(reloaded.get("timeout_key").is_none());
        assert!(reloaded.get("infra_key").is_none());

        fs::write(&path, "{not valid json").unwrap();
        let corrupt_fallback = MutantCache::load(&path);
        assert!(corrupt_fallback.entries.is_empty());
    }
}
