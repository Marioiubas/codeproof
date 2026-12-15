//! Key revocation (v0.32).
//!
//! A revocation list is a text file of Ed25519 key ids (the 16-hex-digit
//! ids CodeProof prints and records), one per line; `#` starts a comment.
//! The gate checks every key it is given (`--evidence-key`,
//! `--approver-key`, `--layer-key`, `--sign-key`) and refuses to run with a
//! revoked one (exit 2), so a pipeline still configured with a rotated-out
//! key stops instead of trusting it. `check-decision --revoked` and
//! `audit verify-log --revoked` refuse records signed by a revoked key. Rotation is adding the old key's id here and
//! distributing the new public key; records signed before the revocation
//! stay readable but no longer verify as trusted.

use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevocationList {
    ids: BTreeSet<String>,
}

impl RevocationList {
    pub fn parse(text: &str) -> Result<Self> {
        let mut ids = BTreeSet::new();
        for (i, line) in text.lines().enumerate() {
            let id = line.split('#').next().unwrap_or_default().trim();
            if id.is_empty() {
                continue;
            }
            if !(id.len() >= 8 && id.bytes().all(|b| b.is_ascii_hexdigit())) {
                bail!("line {}: {id:?} is not a key id (hex)", i + 1);
            }
            ids.insert(id.to_ascii_lowercase());
        }
        Ok(Self { ids })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read revocation list {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    pub fn is_revoked(&self, key_id: &str) -> bool {
        self.ids.contains(&key_id.to_ascii_lowercase())
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// The key id of a public or private key PEM, as signatures record it.
pub fn key_id(path: &Path) -> Result<String> {
    let pem =
        std::fs::read(path).with_context(|| format!("Failed to read key {}", path.display()))?;
    let text = String::from_utf8_lossy(&pem);
    if text.contains("PRIVATE KEY") {
        // Sign an empty message: the returned id is the public key's.
        let (id, _) = crate::artifact::sign_message_ed25519(b"codeproof-key-id", path)?;
        return Ok(id);
    }
    Ok(crate::artifact::compute_public_key_id(&pem))
}
