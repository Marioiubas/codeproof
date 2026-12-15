//! Transparency log (v0.32): an append-only, hash-chained record of gate
//! decisions, approvals and key revocations.
//!
//! The log is a JSON Lines file. Each entry holds a sequence number, the
//! time it was appended, the kind of record, the SHA-256 of the record's
//! exact bytes, the record itself, the hash of the previous entry and its
//! own hash:
//!
//! ```text
//! hash = sha256("codeproof-log/1\n" seq "\n" prev "\n" kind "\n" record_sha256 "\n" appended_at "\n")
//! ```
//!
//! `audit verify-log` recomputes every hash and link, so editing,
//! deleting, inserting or reordering an entry is detected. Removing entries
//! from the end leaves a shorter chain that is still consistent; a signed
//! checkpoint (`audit checkpoint`: the head's sequence number and hash,
//! signed with an Ed25519 key) pins the length, and `verify-log
//! --checkpoint` refuses a log that no longer contains the checkpointed
//! head. Publish checkpoints somewhere the log's writer cannot rewrite.
//!
//! `audit export --format siem` writes one flat JSON object per entry
//! (time, kind, outcome, subject, policy digest, entry hash) for a SIEM.

use crate::accept::evidence::sha256_hex;
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::path::Path;

pub const SCHEMA: &str = "codeproof-log/1";
pub const CHECKPOINT_SCHEMA: &str = "codeproof-log-checkpoint/1";
/// The `prev` of the first entry.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Kinds of record the log accepts.
pub const KINDS: &[&str] = &["decision", "approval", "revocation", "policy"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub schema: String,
    pub seq: u64,
    pub appended_at: Timestamp,
    pub kind: String,
    /// SHA-256 of `record`.
    pub record_sha256: String,
    /// The record exactly as given to `append` (JSON text), so its digest
    /// can be recomputed byte for byte.
    pub record: String,
    pub prev: String,
    pub hash: String,
}

fn entry_hash(seq: u64, prev: &str, kind: &str, record_sha256: &str, at: &Timestamp) -> String {
    sha256_hex(format!("{SCHEMA}\n{seq}\n{prev}\n{kind}\n{record_sha256}\n{at}\n").as_bytes())
}

/// Reads every entry; a line that does not parse is an error naming it.
pub fn read(path: &Path) -> Result<Vec<Entry>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            bail!("{}:{}: blank line in the log", path.display(), i + 1);
        }
        let e: Entry = serde_json::from_str(line)
            .with_context(|| format!("{}:{}: not a log entry", path.display(), i + 1))?;
        out.push(e);
    }
    Ok(out)
}

/// Appends one record. The record must be JSON; it is stored as given,
/// and its digest is that of `bytes` exactly. The previous entries are
/// verified first: nothing is appended to a broken chain.
pub fn append(path: &Path, kind: &str, bytes: &[u8]) -> Result<Entry> {
    if !KINDS.contains(&kind) {
        bail!("log kind must be one of {KINDS:?}, not {kind:?}");
    }
    let record = std::str::from_utf8(bytes).context("the record is not UTF-8")?;
    serde_json::from_str::<Value>(record).context("the record is not JSON")?;
    let _lock = Lock::acquire(path)?;
    let entries = read(path)?;
    if let Err(why) = verify_entries(&entries) {
        bail!("refusing to append to {}: {why}", path.display());
    }
    let (seq, prev) = match entries.last() {
        Some(e) => (e.seq + 1, e.hash.clone()),
        None => (0, GENESIS.to_string()),
    };
    let appended_at = Timestamp::now();
    let record_sha256 = sha256_hex(bytes);
    let hash = entry_hash(seq, &prev, kind, &record_sha256, &appended_at);
    let e = Entry {
        schema: SCHEMA.into(),
        seq,
        appended_at,
        kind: kind.into(),
        record_sha256,
        record: record.to_string(),
        prev,
        hash,
    };
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Failed to open {}", path.display()))?;
    writeln!(f, "{}", serde_json::to_string(&e)?)?;
    f.sync_all()?;
    Ok(e)
}

/// An exclusive lock on `<log>.lock`, so two writers cannot both link
/// to the same head and fork the chain. Created with `create_new`; a lock
/// older than a minute is taken to be left by a crashed writer.
struct Lock(std::path::PathBuf);

impl Lock {
    fn acquire(log: &Path) -> Result<Self> {
        let mut name = log.as_os_str().to_owned();
        name.push(".lock");
        let path = std::path::PathBuf::from(name);
        let start = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(60));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if start.elapsed() > std::time::Duration::from_secs(30) {
                        bail!("{} is locked by another writer", log.display());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot lock {}", log.display()));
                }
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Why the chain is broken, or Ok with its length.
pub fn verify_entries(entries: &[Entry]) -> std::result::Result<usize, String> {
    let mut prev = GENESIS.to_string();
    let mut last_time: Option<Timestamp> = None;
    for (i, e) in entries.iter().enumerate() {
        let at = format!("entry {i}");
        if e.schema != SCHEMA {
            return Err(format!("{at}: unsupported schema {:?}", e.schema));
        }
        if e.seq != i as u64 {
            return Err(format!(
                "{at}: sequence number {} (expected {i}): an entry was removed, inserted or moved",
                e.seq
            ));
        }
        if !KINDS.contains(&e.kind.as_str()) {
            return Err(format!("{at}: unknown kind {:?}", e.kind));
        }
        if e.prev != prev {
            return Err(format!("{at}: does not link to the entry before it"));
        }
        if sha256_hex(e.record.as_bytes()) != e.record_sha256 {
            return Err(format!("{at}: the record does not match its digest"));
        }
        if entry_hash(e.seq, &e.prev, &e.kind, &e.record_sha256, &e.appended_at) != e.hash {
            return Err(format!("{at}: hash does not match its contents"));
        }
        if last_time.is_some_and(|t| e.appended_at < t) {
            return Err(format!("{at}: appended before the entry it follows"));
        }
        last_time = Some(e.appended_at);
        prev = e.hash.clone();
    }
    Ok(entries.len())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    pub schema: String,
    /// Entries in the log when the checkpoint was made.
    pub size: u64,
    /// Hash of the last of them.
    pub head: String,
    pub signed_at: Timestamp,
    pub key_id: String,
    pub signature_hex: String,
}

fn checkpoint_message(size: u64, head: &str, at: &Timestamp) -> String {
    format!("{CHECKPOINT_SCHEMA}\nsize:{size}\nhead:{head}\nsigned_at:{at}\n")
}

/// Signs the current head of the log.
pub fn checkpoint(path: &Path, key: &Path) -> Result<Checkpoint> {
    let entries = read(path)?;
    if let Err(why) = verify_entries(&entries) {
        bail!("refusing to checkpoint {}: {why}", path.display());
    }
    let Some(last) = entries.last() else {
        bail!("{} is empty: nothing to checkpoint", path.display());
    };
    let signed_at = Timestamp::now();
    let size = entries.len() as u64;
    let (key_id, signature_hex) = crate::artifact::sign_message_ed25519(
        checkpoint_message(size, &last.hash, &signed_at).as_bytes(),
        key,
    )?;
    Ok(Checkpoint {
        schema: CHECKPOINT_SCHEMA.into(),
        size,
        head: last.hash.clone(),
        signed_at,
        key_id,
        signature_hex,
    })
}

/// What `verify-log` found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogVerdict {
    pub valid: bool,
    pub entries: usize,
    pub reason: Option<String>,
    pub checkpoint: Option<String>,
}

/// Verifies the chain and, when given, a checkpoint and its key: the log
/// must still hold the checkpointed head at the checkpointed position.
pub fn verify(path: &Path, cp: Option<(&Checkpoint, &Path)>) -> Result<LogVerdict> {
    let entries = read(path)?;
    let n = match verify_entries(&entries) {
        Ok(n) => n,
        Err(why) => {
            return Ok(LogVerdict {
                valid: false,
                entries: entries.len(),
                reason: Some(why),
                checkpoint: None,
            });
        }
    };
    let mut verdict = LogVerdict {
        valid: true,
        entries: n,
        reason: None,
        checkpoint: None,
    };
    if let Some((c, key)) = cp {
        let fail = |why: String| LogVerdict {
            valid: false,
            entries: n,
            reason: Some(why),
            checkpoint: Some(format!("{}@{}", c.size, c.head)),
        };
        if c.schema != CHECKPOINT_SCHEMA {
            return Ok(fail(format!(
                "unsupported checkpoint schema {:?}",
                c.schema
            )));
        }
        let ok = crate::artifact::verify_message_ed25519(
            checkpoint_message(c.size, &c.head, &c.signed_at).as_bytes(),
            &c.key_id,
            &c.signature_hex,
            key,
        )?;
        if !ok {
            return Ok(fail("the checkpoint signature does not verify".into()));
        }
        if c.size == 0 || (n as u64) < c.size {
            return Ok(fail(format!(
                "the log has {n} entries, fewer than the {} checkpointed: entries were removed",
                c.size
            )));
        }
        if entries[(c.size - 1) as usize].hash != c.head {
            return Ok(fail("the log no longer holds the checkpointed head".into()));
        }
        verdict.checkpoint = Some(format!("{}@{}", c.size, c.head));
    }
    Ok(verdict)
}

/// One flat object per entry, for a SIEM.
pub fn siem_lines(entries: &[Entry]) -> Vec<Value> {
    entries
        .iter()
        .map(|e| {
            let r: Value = serde_json::from_str(&e.record).unwrap_or(Value::Null);
            let pick = |ptrs: &[&str]| {
                ptrs.iter()
                    .find_map(|p| r.pointer(p).filter(|v| !v.is_null()).cloned())
                    .unwrap_or(Value::Null)
            };
            serde_json::json!({
                "timestamp": e.appended_at.to_string(),
                "source": "codeproof",
                "event_kind": e.kind,
                "seq": e.seq,
                "outcome": pick(&["/outcome", "/status"]),
                "subject": pick(&["/subjects/0/name", "/subject/name", "/subject"]),
                "policy_digest": pick(&["/policy_digest", "/policy/digest"]),
                "key_id": pick(&["/key_id", "/signature/key_id", "/approver_key_id"]),
                "record_sha256": e.record_sha256,
                "entry_hash": e.hash,
                "prev_hash": e.prev,
            })
        })
        .collect()
}
