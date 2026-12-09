//! Detached Ed25519 attestations over a file's bytes, for a stated purpose.
//!
//! A reviewer signs the exact bytes of a file they vouch for: a human label
//! file, or a reviewed list of candidates to add to a golden set. The
//! purpose is part of the signed message, so an attestation made for one
//! purpose cannot be replayed for another.
//!
//! What a valid attestation shows: the holder of the key approved these
//! exact bytes for this purpose. It does not show who the key belongs to,
//! that the reviewers named inside the file are distinct people, or that the
//! labels are right. Which keys are trusted is the caller's decision.

use crate::accept::evidence::sha256_hex;
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SCHEMA: &str = "codeproof-attestation/1";

/// Purposes CodeProof itself checks.
pub const HUMAN_LABELS: &str = "human-labels";
pub const GOLDEN_ADDITIONS: &str = "golden-additions";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub schema: String,
    pub purpose: String,
    /// `sha256:<hex>` of the attested file.
    pub file_digest: String,
    /// Who the signer says they are; not verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    pub signed_at: Timestamp,
    pub key_id: String,
    pub signature_hex: String,
}

fn message(purpose: &str, file_digest: &str, signed_at: &Timestamp) -> String {
    format!("{SCHEMA}\npurpose:{purpose}\nfile:{file_digest}\nsigned_at:{signed_at}\n")
}

fn check_purpose(purpose: &str) -> Result<()> {
    if purpose.is_empty()
        || !purpose
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        bail!("purpose must be non-empty and use only letters, digits, '-', '_' and '.'");
    }
    Ok(())
}

pub fn file_digest(path: &Path) -> Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    Ok(format!("sha256:{}", sha256_hex(&bytes)))
}

/// Signs `file` for `purpose` with an Ed25519 private key PEM.
pub fn sign(file: &Path, purpose: &str, key: &Path, signer: Option<String>) -> Result<Attestation> {
    check_purpose(purpose)?;
    let file_digest = file_digest(file)?;
    let signed_at = Timestamp::now();
    let (key_id, signature_hex) = crate::artifact::sign_message_ed25519(
        message(purpose, &file_digest, &signed_at).as_bytes(),
        key,
    )?;
    Ok(Attestation {
        schema: SCHEMA.into(),
        purpose: purpose.into(),
        file_digest,
        signer,
        signed_at,
        key_id,
        signature_hex,
    })
}

pub fn load(path: &Path) -> Result<Attestation> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let a: Attestation = serde_json::from_str(&text)
        .with_context(|| format!("{} is not an attestation", path.display()))?;
    if a.schema != SCHEMA {
        bail!(
            "{}: unsupported attestation schema {:?}",
            path.display(),
            a.schema
        );
    }
    Ok(a)
}

/// Why an attestation does not hold, or Ok(()) when it does.
pub fn verify(
    att: &Attestation,
    file: &Path,
    purpose: &str,
    public_key: &Path,
) -> Result<std::result::Result<(), String>> {
    if att.schema != SCHEMA {
        return Ok(Err(format!("unsupported schema {:?}", att.schema)));
    }
    if att.purpose != purpose {
        return Ok(Err(format!(
            "the attestation is for {:?}, not {purpose:?}",
            att.purpose
        )));
    }
    let digest = file_digest(file)?;
    if att.file_digest != digest {
        return Ok(Err(format!(
            "the attestation covers {}, but {} is {digest}",
            att.file_digest,
            file.display()
        )));
    }
    let ok = crate::artifact::verify_message_ed25519(
        message(&att.purpose, &att.file_digest, &att.signed_at).as_bytes(),
        &att.key_id,
        &att.signature_hex,
        public_key,
    )?;
    if !ok {
        return Ok(Err(
            "the signature does not verify against the given public key".into(),
        ));
    }
    Ok(Ok(()))
}

/// Verifies and turns any failure into an error.
pub fn require(att: &Attestation, file: &Path, purpose: &str, public_key: &Path) -> Result<()> {
    match verify(att, file, purpose, public_key)? {
        Ok(()) => Ok(()),
        Err(why) => bail!("attestation for {} rejected: {why}", file.display()),
    }
}
