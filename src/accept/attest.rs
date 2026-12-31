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

// ---------------------------------------------------------------------------
// Evaluation-run attestations (v0.31): an in-toto Statement in a DSSE
// envelope, signed by the runner key.
// ---------------------------------------------------------------------------

/// The in-toto Statement type.
pub const INTOTO_STATEMENT: &str = "https://in-toto.io/Statement/v1";
/// The predicate type of a CodeProof evaluation run.
pub const EVAL_RUN_PREDICATE: &str = "https://codeproof.dev/attestation/eval-run/v1";
/// DSSE payload type for in-toto statements.
pub const DSSE_PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Decodes canonical standard base64 (padding required, no whitespace,
/// unused bits zero).
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let t = text.as_bytes();
    if !t.len().is_multiple_of(4) {
        return None;
    }
    let val = |c: u8| B64.iter().position(|&x| x == c).map(|p| p as u32);
    let mut out = Vec::with_capacity(t.len() / 4 * 3);
    for (ci, chunk) in t.chunks(4).enumerate() {
        let last = ci == t.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            let v = if i >= 4 - pad { 0 } else { val(c)? };
            n |= v << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    // Only the canonical encoding: leftover bits in the last character
    // (`0=` vs `1=`) would let one payload have several spellings.
    (base64_encode(&out) == text).then_some(out)
}

/// DSSE pre-authentication encoding.
fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut m = format!(
        "DSSEv1 {} {payload_type} {} ",
        payload_type.len(),
        payload.len()
    )
    .into_bytes();
    m.extend_from_slice(payload);
    m
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DsseEnvelope {
    pub payload_type: String,
    pub payload: String,
    pub signatures: Vec<DsseSignature>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsseSignature {
    pub keyid: String,
    pub sig: String,
}

/// What went into an evaluation run, beyond the report itself.
#[derive(Debug, Clone, Default)]
pub struct EvalRunInputs {
    /// Runner binaries or scripts, hashed into the predicate.
    pub runner_files: Vec<std::path::PathBuf>,
    /// Seeds the runner used, as given.
    pub seeds: Vec<String>,
}

/// The in-toto Statement for one evaluation report: its subject is the
/// report file's bytes; the predicate names the datasets, predictions and
/// contracts the report recorded, the runner's digest and the seeds: those
/// given, and the one that the report says was sent to an endpoint.
/// A report produced on ComputeMesh is marked `worker_attested: false`:
/// the worker that ran it signed nothing.
pub fn eval_run_statement(report: &Path, inputs: &EvalRunInputs) -> Result<serde_json::Value> {
    use serde_json::json;
    let raw =
        std::fs::read(report).with_context(|| format!("Failed to read {}", report.display()))?;
    let r: crate::accept::evidence::AcceptanceReport = serde_json::from_slice(&raw)
        .with_context(|| format!("{} is not an acceptance report", report.display()))?;
    // What it said when it was sealed is not known. One without a seal claims
    // nothing (1.0.0-rc.13 audit).
    r.refuse_broken_seal(&String::from_utf8_lossy(&raw), report)?;
    let mut runners = Vec::new();
    for f in &inputs.runner_files {
        runners.push(json!({
            "path": f.display().to_string(),
            "digest": { "sha256": sha256_hex(&std::fs::read(f).with_context(|| format!("Failed to read runner {}", f.display()))?) },
        }));
    }
    let materials: Vec<_> = r
        .sources
        .iter()
        .map(|s| {
            json!({
                "kind": s.kind,
                "path": s.path,
                "digest": { "sha256": s.digest.strip_prefix("sha256:").unwrap_or(&s.digest) },
            })
        })
        .collect();
    // A remote run is marked by its source, or, on paths that ended before
    // a source was recorded, by its checks' execution mode.
    let computemesh = r.sources.iter().any(|s| s.kind.starts_with("computemesh"))
        || r.checks.iter().any(|c| {
            c.attributes
                .get("execution_mode")
                .is_some_and(|m| m == "remote")
        });
    // What the caller states, and what `eval model --endpoint` recorded.
    let mut seeds = inputs.seeds.clone();
    for c in &r.checks {
        let recorded = c.attributes.get("sampling_seed");
        let recorded = recorded.filter(|s| s.parse::<u64>().is_ok() && !seeds.contains(s));
        seeds.extend(recorded.cloned());
    }
    let name = report
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "report.json".into());
    Ok(json!({
        "_type": INTOTO_STATEMENT,
        "subject": [{ "name": name, "digest": { "sha256": sha256_hex(&raw) } }],
        "predicateType": EVAL_RUN_PREDICATE,
        "predicate": {
            "evaluated": {
                "kind": r.subject.kind.label(),
                "name": r.subject.name,
                "version": r.subject.version,
                "digest": r.subject.digest,
            },
            "verdict": r.verdict,
            "evidence_kinds": r.checks.iter().map(|c| c.kind.label()).collect::<std::collections::BTreeSet<_>>(),
            "materials": materials,
            "runner": runners,
            "seeds": seeds,
            "tool_version": r.tool_version,
            "generated_at": r.generated_at.to_string(),
            "remote": {
                "computemesh": computemesh,
                "worker_attested": !computemesh,
                "note": if computemesh {
                    "produced on a ComputeMesh worker: unsigned at the worker until ComputeMesh supports attestation; this signature covers the bytes the runner received, not their execution"
                } else {
                    "produced and signed by the same runner"
                },
            },
        },
    }))
}

/// Signs a statement into a DSSE envelope with an Ed25519 private key.
pub fn sign_dsse(statement: &serde_json::Value, key: &Path) -> Result<DsseEnvelope> {
    let payload = serde_json::to_vec(statement)?;
    let (keyid, sig_hex) =
        crate::artifact::sign_message_ed25519(&pae(DSSE_PAYLOAD_TYPE, &payload), key)?;
    let sig = hex::decode(&sig_hex).context("signature is not hex")?;
    Ok(DsseEnvelope {
        payload_type: DSSE_PAYLOAD_TYPE.into(),
        payload: base64_encode(&payload),
        signatures: vec![DsseSignature {
            keyid,
            sig: base64_encode(&sig),
        }],
    })
}

/// Verifies a DSSE envelope against a public key and, when `report` is
/// given, that the statement's subject is that file's exact bytes. Returns
/// the statement, or why it does not hold.
pub fn verify_dsse(
    env: &DsseEnvelope,
    public_key: &Path,
    report: Option<&Path>,
) -> Result<std::result::Result<serde_json::Value, String>> {
    if env.payload_type != DSSE_PAYLOAD_TYPE {
        return Ok(Err(format!(
            "payload type {:?} is not in-toto",
            env.payload_type
        )));
    }
    let Some(payload) = base64_decode(&env.payload) else {
        return Ok(Err("payload is not base64".into()));
    };
    let mut verified = false;
    for s in &env.signatures {
        let Some(sig) = base64_decode(&s.sig) else {
            continue;
        };
        if crate::artifact::verify_message_ed25519(
            &pae(&env.payload_type, &payload),
            &s.keyid,
            &hex::encode(sig),
            public_key,
        )? {
            verified = true;
            break;
        }
    }
    if !verified {
        return Ok(Err(
            "no signature verifies against the given public key".into()
        ));
    }
    let Ok(statement) = serde_json::from_slice::<serde_json::Value>(&payload) else {
        return Ok(Err("payload is not JSON".into()));
    };
    if statement["_type"] != INTOTO_STATEMENT || statement["predicateType"] != EVAL_RUN_PREDICATE {
        return Ok(Err("not a CodeProof eval-run statement".into()));
    }
    if let Some(path) = report {
        let want = sha256_hex(
            &std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?,
        );
        let ok = statement["subject"]
            .as_array()
            .is_some_and(|s| s.iter().any(|x| x["digest"]["sha256"] == want.as_str()));
        if !ok {
            return Ok(Err(format!(
                "the statement does not cover {} (sha256 {want})",
                path.display()
            )));
        }
    }
    Ok(Ok(statement))
}

#[cfg(test)]
mod dsse_tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for s in ["", "f", "fo", "foo", "foob", "fooba", "foobar"] {
            let e = base64_encode(s.as_bytes());
            assert_eq!(base64_decode(&e).unwrap(), s.as_bytes(), "{s}");
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert!(base64_decode("Zm8").is_none());
        assert!(base64_decode("Z===").is_none());
    }

    #[test]
    fn pae_matches_the_dsse_spec() {
        assert_eq!(
            pae("http://example.com/HelloWorld", b"hello world"),
            b"DSSEv1 29 http://example.com/HelloWorld 11 hello world".to_vec()
        );
    }
}
