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
//! A command that reports a record as logged (exit 0) has it in a log that
//! verifies; one that fails (exit 2) has left the log as it was. An entry that
//! cannot be written whole is therefore taken back, and where the disk refuses
//! that as well, the error says what the file holds now.
//!
//! `audit export --format siem` writes one flat JSON object per entry
//! (time, kind, outcome, subject, policy digest, entry hash) for a SIEM.

use crate::accept::evidence::sha256_hex;
use crate::accept::log_lock::{Lock, Patience};
use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const SCHEMA: &str = "codeproof-log/1";
pub const CHECKPOINT_SCHEMA: &str = "codeproof-log-checkpoint/1";
/// The `prev` of the first entry.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Kinds of record the log accepts.
pub const KINDS: &[&str] = &["decision", "approval", "revocation", "policy"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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

/// Whether a logged decision or approval is in a format this release
/// reads. A newer one is refused by name rather than skipped: skipping it
/// would silently drop the floors, anchors and revocations it carries.
fn record_format_supported(e: &Entry) -> std::result::Result<(), String> {
    let field = match e.kind.as_str() {
        "decision" => "schema_version",
        "approval" => "version",
        _ => return Ok(()),
    };
    let Ok(r) = serde_json::from_str::<Value>(&e.record) else {
        return Ok(());
    };
    match (e.kind.as_str(), r.get(field)) {
        ("decision", Some(Value::String(v))) => crate::schemas::check_version(
            "decision",
            v,
            crate::accept::gate::DECISION_SCHEMA_VERSION,
        ),
        ("approval", Some(v)) if !matches!(v.as_u64(), Some(1 | 2)) => {
            Err(format!("approval format version {v} is not supported"))
        }
        _ => Ok(()),
    }
}

/// Reads every entry; a line that does not parse is an error naming it.
pub fn read(path: &Path) -> Result<Vec<Entry>> {
    let Some(mut log) = open(path)? else {
        return Ok(Vec::new());
    };
    // A writer may be in the middle of the last line: a reader has no lock.
    // Nobody is when the log has not changed for a second.
    // (A pipe can be read only once.)
    let again = log.metadata().is_ok_and(|m| m.is_file());
    let start = std::time::Instant::now();
    let (mut held, mut since) = (0, start);
    loop {
        let bytes = read_all(&mut log, path)?;
        if bytes.len() != held {
            (held, since) = (bytes.len(), std::time::Instant::now());
        }
        let whole = matches!(bytes.last(), None | Some(b'\n'));
        let entries = to_text(bytes, path).and_then(|text| parse(&text, path));
        let given_up = !again || since.elapsed().as_secs() >= 1 || start.elapsed().as_secs() >= 30;
        if whole || entries.is_ok() || given_up {
            return entries;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        log.rewind()
            .with_context(|| format!("Failed to read {}", path.display()))?;
    }
}

/// Refuses `out` as the place of another file if writing it would replace the
/// log at `path` or one of its lock files. Makes the directory of `out`.
#[doc(hidden)]
pub fn refuse_as_output(path: &Path, out: &Path) -> Result<()> {
    crate::output::refuse_planted_links(out)?;
    if crate::output::with_patience(|| Ok(super::log_lock::is_file_of(path, out)?))
        .with_context(|| format!("Failed to write {}", out.display()))?
    {
        bail!(
            "{} is the log {} itself or its lock: it would be replaced",
            out.display(),
            path.display()
        );
    }
    // Appending makes no directory. And what `new/../a.jsonl` is, nothing
    // tells while there is no `new`.
    super::log_lock::directory(path).with_context(|| format!("Failed to open {}", path.display()))
}

/// The log, or none if it is not there yet.
fn open(path: &Path) -> Result<Option<std::fs::File>> {
    if !path.exists() {
        return Ok(None);
    }
    std::fs::File::open(path)
        .map(Some)
        .with_context(|| format!("Failed to read {}", path.display()))
}

fn read_all(log: &mut std::fs::File, path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    log.read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    Ok(bytes)
}

fn to_text(bytes: Vec<u8>, path: &Path) -> Result<String> {
    String::from_utf8(bytes).with_context(|| format!("Failed to read {}", path.display()))
}

/// Parses the text of a log read from `path` (named in errors only).
#[doc(hidden)]
pub fn parse(text: &str, path: &Path) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            bail!("{}:{}: blank line in the log", path.display(), i + 1);
        }
        let e: Entry = serde_json::from_str(line)
            .with_context(|| format!("{}:{}: not a log entry", path.display(), i + 1))?;
        if let Err(why) = record_format_supported(&e) {
            bail!(
                "{}:{}: {why}; upgrade CodeProof to read this log",
                path.display(),
                i + 1
            );
        }
        out.push(e);
    }
    Ok(out)
}

/// Appends one record. The record must be JSON; it is stored as given,
/// and its digest is that of `bytes` exactly. The previous entries are
/// verified first: nothing is appended to a broken chain. An error means
/// that the record is not in the log, unless it says otherwise.
pub fn append(path: &Path, kind: &str, bytes: &[u8]) -> Result<Entry> {
    append_then(&Disk::REAL, path, kind, bytes, |_| Ok(()), |_, ()| ()).map(|(e, ())| e)
}

/// What a log asks of the disk. Tests have these fail.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Disk {
    pub write: fn(&mut File, &[u8]) -> std::io::Result<()>,
    pub sync: fn(&File) -> std::io::Result<()>,
    pub cut: fn(&File, u64) -> std::io::Result<()>,
}

impl Disk {
    pub const REAL: Self = Self {
        write: |f, bytes| f.write_all(bytes),
        sync: File::sync_all,
        cut: File::set_len,
    };
}

/// [`append`], if `ready` accepts the entries the log holds by then. No
/// other writer can add one between that check and this entry, nor before
/// `then` is done: what `then` leaves is that of the last entry. It gets
/// what `ready` has prepared, which is dropped if nothing is logged. Both
/// must be short and wait for no reader: an interrupt waits for `then`, and
/// other writers for both.
#[doc(hidden)]
pub fn append_then<P, T>(
    disk: &Disk,
    path: &Path,
    kind: &str,
    bytes: &[u8],
    ready: impl FnOnce(&[Entry]) -> Result<P>,
    then: impl FnOnce(&Entry, P) -> T,
) -> Result<(Entry, T)> {
    if !KINDS.contains(&kind) {
        bail!("log kind must be one of {KINDS:?}, not {kind:?}");
    }
    let record = std::str::from_utf8(bytes).context("the record is not UTF-8")?;
    let parsed = serde_json::from_str::<Value>(record).context("the record is not JSON")?;
    super::keys::check_revocation(kind, record, &parsed)?;
    // Before a lock file is made, or removed, where a link leads.
    crate::output::refuse_planted_append(path)?;
    let patience = Patience::new();
    let lock = Lock::acquire(path, &patience)?;
    let text = match open(path)? {
        Some(mut log) => to_text(read_all(&mut log, path)?, path)?,
        None => String::new(),
    };
    let entries = parse(&text, path)?;
    if let Err(why) = verify_entries(&entries) {
        bail!("refusing to append to {}: {why}", path.display());
    }
    let (seq, prev) = match entries.last() {
        Some(e) => (e.seq + 1, e.hash.clone()),
        None => (0, GENESIS.to_string()),
    };
    let appended_at = time_after(entries.last(), &patience)
        .with_context(|| format!("refusing to append to {}", path.display()))?;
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
    if let Err(why) = record_format_supported(&e) {
        bail!("refusing to log a record that this release could not read again: {why}");
    }
    let prepared = ready(&entries)?;
    if kind != "revocation" {
        let revoked = revocations(&entries);
        for (what, id) in signing_keys(&parsed) {
            if let Some(at) = revoked.get(&id) {
                bail!(
                    "refusing to log a record that relies on key {id} ({what}), revoked at entry {at}"
                );
            }
        }
    }
    let mut line = serde_json::to_string(&e)?;
    line.push('\n');
    // The last writer died before its newline. Its entry is whole.
    if !text.is_empty() && !text.ends_with('\n') {
        line.insert(0, '\n');
    }
    let Some(hold) = crate::interrupt::hold() else {
        bail!(
            "interrupted: the record was not logged in {}",
            path.display()
        );
    };
    let log = path.display();
    hold.say(format!(
        "interrupted while entry {seq} of {log} was being written: it may be there, or a part of it; check with `codeproof audit verify-log`"
    ));
    let written = write_line(disk, path, text.len() as u64, &line, seq);
    if let Err(why) = &written {
        hold.say(format!("interrupted: {why:#}"));
    }
    written?;
    // From here on a signal can end the command before it says so itself.
    let logged = format!(
        "interrupted: the record is in the log, as entry {seq} of {log} ({})",
        e.hash
    );
    hold.say(format!(
        "{logged}; what was to be written after that may be missing"
    ));
    let done = then(&e, prepared);
    hold.say(logged);
    drop(lock);
    drop(hold);
    Ok((e, done))
}

/// The time of the next entry, which must not be earlier than the `last`
/// one's. A clock that is slightly behind is waited for.
fn time_after(last: Option<&Entry>, patience: &Patience) -> Result<Timestamp> {
    loop {
        let now = Timestamp::now();
        let Some(last) = last.map(|e| e.appended_at).filter(|t| *t > now) else {
            return Ok(now);
        };
        let behind = std::time::Duration::try_from(last.duration_since(now)).unwrap_or_default();
        if behind > patience.left() {
            bail!(
                "the clock says {now}, but the last entry was appended at {last}: correct the clock, or, if that entry's time is wrong, see \"A log that is refused\" in docs/OPERATIONS.md"
            );
        }
        std::thread::sleep(behind.min(std::time::Duration::from_millis(100)));
    }
}

/// Adds `line`, entry `seq`, to a log of `held` bytes, all of it or, on an
/// error, nothing. The error says so if the disk allows neither.
fn write_line(disk: &Disk, path: &Path, held: u64, line: &str, seq: u64) -> Result<()> {
    let log = path.display();
    let not_logged = || format!("the record was not logged in {log}");
    let mut f = crate::output::open_append(path).with_context(not_logged)?;
    if f.metadata().with_context(not_logged)?.len() != held {
        return Err(anyhow::anyhow!("another program changed the log meanwhile"))
            .with_context(not_logged);
    }
    // An append goes to the end wherever we are, but macOS measures a limit
    // on the size of files from here: with a log beyond the limit it wrote the
    // first bytes, and then refused to cut the log back to a size beyond it.
    f.seek(SeekFrom::Start(held)).with_context(not_logged)?;
    let Err(e) = (disk.write)(&mut f, line.as_bytes()).and_then(|()| (disk.sync)(&f)) else {
        return Ok(());
    };
    drop(f);
    let check = "check with `codeproof audit verify-log`";
    Err(match take_back(disk, path, held, line) {
        Left::Nothing => anyhow::Error::new(e).context(not_logged()),
        Left::Unconfirmed(u) => anyhow::anyhow!(
            "{}: {e}. The entry was taken back, but the disk does not confirm that either ({u}): if this machine stops now, the entry may be there again; {check} then",
            not_logged()
        ),
        Left::Part(n, u) => anyhow::anyhow!(
            "{}: {e}. The first {n} bytes of the entry are still at the end of the file, because they could not be taken back ({u}): remove that incomplete last line, and nothing else. The log had {held} bytes before",
            not_logged()
        ),
        Left::Whole(u) => anyhow::anyhow!(
            "the record is in {log}, as entry {seq}, but the disk does not confirm it ({e}), and it could not be taken back ({u}). Do not append it again: {check} whether the entry is there once the disk works"
        ),
        Left::Others => anyhow::anyhow!(
            "the record may be in {log}, as entry {seq}: the disk reports an error ({e}), and the entry was not taken back, because another program has written to the log meanwhile; {check}"
        ),
        Left::Unknown(u) => anyhow::anyhow!(
            "the record may be in {log}, as entry {seq}, or a part of it: the disk reports an error ({e}), and the entry could not be taken back ({u}); {check}. The log had {held} bytes before"
        ),
    })
}

/// What the log holds of an entry whose writing failed.
enum Left {
    Nothing,
    /// Nothing, as far as the system knows; the disk has failed to say so.
    Unconfirmed(std::io::Error),
    /// So many bytes.
    Part(usize, std::io::Error),
    Whole(std::io::Error),
    /// What another program has written, which is not to be cut off.
    Others,
    Unknown(std::io::Error),
}

/// Cuts what was written of `line` off a log that had `held` bytes.
fn take_back(disk: &Disk, path: &Path, held: u64, line: &str) -> Left {
    let mut found = Vec::new();
    let read = File::open(path).and_then(|mut f| {
        f.seek(SeekFrom::Start(held))?;
        f.take(line.len() as u64 + 1).read_to_end(&mut found)
    });
    if read.is_ok() && !line.as_bytes().starts_with(&found) {
        return Left::Others;
    }
    // A file opened to append may not be cut on Windows.
    let cut = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| {
            // Never made longer, and nothing cut off that is not known.
            if f.metadata()?.len() > held + line.len() as u64 {
                return Err(std::io::Error::other("the file is longer than expected"));
            }
            if read.is_ok() && found.is_empty() {
                return Ok(f);
            }
            (disk.cut)(&f, held).map(|()| f)
        });
    match cut {
        Ok(f) => match (disk.sync)(&f) {
            Ok(()) => Left::Nothing,
            // Not a byte of it was written.
            Err(_) if read.is_ok() && found.is_empty() => Left::Nothing,
            Err(u) => Left::Unconfirmed(u),
        },
        Err(u) => match found.len() {
            _ if read.is_err() => Left::Unknown(u),
            // The newline that the entry before was missing.
            0 => Left::Nothing,
            1 if line.starts_with('\n') => Left::Nothing,
            // An entry is whole without its newline.
            n if n + 1 >= line.len() => Left::Whole(u),
            n => Left::Part(n, u),
        },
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// Countersignatures by witnesses (v0.33): each witness checked that
    /// the log it holds has this head at this size before signing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub witnesses: Vec<WitnessSignature>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WitnessSignature {
    pub key_id: String,
    pub signed_at: Timestamp,
    pub signature_hex: String,
}

pub const WITNESS_SCHEMA: &str = "codeproof-log-witness/1";

fn witness_message(size: u64, head: &str, at: &Timestamp) -> String {
    format!("{WITNESS_SCHEMA}\nsize:{size}\nhead:{head}\nsigned_at:{at}\n")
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
    let kid = super::keys::key_id(key)?;
    if let Some(at) = revocations(&entries).get(&kid) {
        bail!("refusing to checkpoint with key {kid}: it was revoked at entry {at}");
    }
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
        witnesses: Vec::new(),
    })
}

/// Whether `entries` hold `cp`'s head at its size.
fn holds(entries: &[Entry], size: u64, head: &str) -> bool {
    size > 0 && (entries.len() as u64) >= size && entries[(size - 1) as usize].hash == head
}

/// Countersigns `cp` as a witness: the log at `path` (the witness's own
/// copy) must verify and hold the checkpointed head; with `previous` (a
/// checkpoint this witness signed earlier), it must also still hold that
/// one, so the log only grew between the two.
pub fn cosign(
    path: &Path,
    cp: &Checkpoint,
    key: &Path,
    previous: Option<&Checkpoint>,
) -> Result<Checkpoint> {
    let entries = read(path)?;
    if let Err(why) = verify_entries(&entries) {
        bail!("refusing to witness {}: {why}", path.display());
    }
    if cp.schema != CHECKPOINT_SCHEMA {
        bail!("unsupported checkpoint schema {:?}", cp.schema);
    }
    if !holds(&entries, cp.size, &cp.head) {
        bail!(
            "refusing to witness: {} does not hold the checkpointed head at entry {}",
            path.display(),
            cp.size
        );
    }
    if let Some(p) = previous {
        if p.size > cp.size {
            bail!(
                "refusing to witness: the checkpoint ({} entries) is shorter than the previous one ({}): the log was truncated",
                cp.size,
                p.size
            );
        }
        if !holds(&entries, p.size, &p.head) {
            bail!(
                "refusing to witness: {} no longer holds the previous checkpoint's head: history was rewritten",
                path.display()
            );
        }
    }
    let revoked = revocations(&entries);
    if let Some(at) = revoked.get(&cp.key_id.to_ascii_lowercase()) {
        bail!(
            "refusing to witness: the checkpoint key {} was revoked at entry {at}",
            cp.key_id
        );
    }
    let mine = super::keys::key_id(key)?;
    if let Some(at) = revoked.get(&mine) {
        bail!("refusing to witness with key {mine}: it was revoked at entry {at}");
    }
    let signed_at = Timestamp::now();
    let (key_id, signature_hex) = crate::artifact::sign_message_ed25519(
        witness_message(cp.size, &cp.head, &signed_at).as_bytes(),
        key,
    )?;
    if key_id == cp.key_id {
        bail!("a witness must not use the checkpoint's own signing key");
    }
    let mut out = cp.clone();
    out.witnesses.retain(|w| w.key_id != key_id);
    out.witnesses.push(WitnessSignature {
        key_id,
        signed_at,
        signature_hex,
    });
    Ok(out)
}

/// Refuses `previous` unless the witness with `key`, or with the public key of
/// one of its `former` ones, countersigned it. Whoever hands over a shorter or
/// unsigned one would choose how much of the history is looked at.
pub fn witnessed_before(
    path: &Path,
    previous: &Checkpoint,
    key: &Path,
    former: &[std::path::PathBuf],
) -> Result<()> {
    let mut own = tempfile::NamedTempFile::new()?;
    own.write_all(&crate::signer::SignerRef::parse(key)?.public_key_pem()?)?;
    let mut keys = former.to_vec();
    // Of a file with several, only the first would count.
    for k in &keys {
        let n = super::keys::public_key_ids(k)?.len();
        if n != 1 {
            bail!(
                "{}: --former-key takes a file with one public key, and this one has {n}: give each in a file of its own",
                k.display()
            );
        }
    }
    keys.push(own.path().to_path_buf());
    if countersigned(&read(path)?, previous, &keys)?.0 == 0 {
        bail!(
            "refusing to witness: the previous checkpoint ({} entries) has no valid signature of this witness. Give the one that `audit cosign` wrote for you; if your key changed since, name the old public key with --former-key; the first time, leave --previous out",
            previous.size
        );
    }
    Ok(())
}

/// Key ids a revocation record revokes: `revoked_key_ids`, or a single
/// `key_id` in records written before 0.33.
pub fn revoked_ids(record: &Value) -> Vec<String> {
    if let Some(a) = record.get("revoked_key_ids").and_then(Value::as_array) {
        return a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
    }
    record
        .get("key_id")
        .and_then(Value::as_str)
        .map(|s| vec![s.trim().to_ascii_lowercase()])
        .unwrap_or_default()
}

/// Keys whose signatures a record relies on, with what each signed.
pub fn signing_keys(record: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut push = |what: String, v: Option<&Value>| {
        if let Some(id) = v.and_then(Value::as_str) {
            out.push((what, id.to_ascii_lowercase()));
        }
    };
    push("signature".into(), record.pointer("/signature/key_id"));
    push(
        "approval".into(),
        record.pointer("/protection/approver_key_id"),
    );
    push("approval".into(), record.get("approver_key_id"));
    // Approvals and attestations name their signer at the top level.
    push("signer".into(), record.get("key_id"));
    if let Some(ls) = record.pointer("/policy/layers").and_then(Value::as_array) {
        for l in ls {
            let name = l.get("name").and_then(Value::as_str).unwrap_or("?");
            push(format!("policy layer {name}"), l.get("key_id"));
        }
    }
    if let Some(es) = record.get("evidence").and_then(Value::as_array) {
        for e in es {
            let p = e.get("path").and_then(Value::as_str).unwrap_or("?");
            push(format!("evidence {p}"), e.get("key_id"));
        }
    }
    out
}

/// Where each key was first revoked in the log: key id → entry seq.
pub fn revocations(entries: &[Entry]) -> std::collections::BTreeMap<String, u64> {
    let mut first = std::collections::BTreeMap::new();
    for e in entries.iter().filter(|e| e.kind == "revocation") {
        let r: Value = serde_json::from_str(&e.record).unwrap_or(Value::Null);
        for id in revoked_ids(&r) {
            first.entry(id).or_insert(e.seq);
        }
    }
    first
}

/// The highest `serial` each policy layer has in the decisions logged so
/// far, by (layer name, layer key id): the gate refuses an older layer
/// signed by the same key (rollback protection). Only decisions `trusted`
/// accepts count, so a floor cannot be raised by an unsigned record.
pub fn layer_serials(
    entries: &[Entry],
    trusted: impl Fn(&str) -> bool,
) -> std::collections::BTreeMap<(String, String), u64> {
    let mut out: std::collections::BTreeMap<(String, String), u64> = Default::default();
    for e in entries.iter().filter(|e| e.kind == "decision") {
        let r: Value = serde_json::from_str(&e.record).unwrap_or(Value::Null);
        let Some(ls) = r.pointer("/policy/layers").and_then(Value::as_array) else {
            continue;
        };
        let mut higher = Vec::new();
        for l in ls {
            if let (Some(n), Some(k), Some(s)) = (
                l.get("name").and_then(Value::as_str),
                l.get("key_id").and_then(Value::as_str),
                l.get("serial").and_then(Value::as_u64),
            ) {
                let layer = (n.to_string(), k.to_ascii_lowercase());
                if out.get(&layer).is_none_or(|m| *m < s) {
                    higher.push((layer, s));
                }
            }
        }
        // Checking a signature is slow: only where it makes a difference.
        if higher.is_empty() || !trusted(&e.record) {
            continue;
        }
        for (layer, s) in higher {
            let m = out.entry(layer).or_insert(s);
            *m = (*m).max(s);
        }
    }
    out
}

/// The first entry that relies on a key revoked earlier in the log.
/// Entries logged before a revocation keep their standing.
pub fn revoked_signature(entries: &[Entry]) -> Option<String> {
    let first = revocations(entries);
    for e in entries.iter().filter(|e| e.kind != "revocation") {
        let r: Value = serde_json::from_str(&e.record).unwrap_or(Value::Null);
        for (what, id) in signing_keys(&r) {
            if let Some(&at) = first.get(&id)
                && at < e.seq
            {
                return Some(format!(
                    "entry {} relies on key {id} ({what}), revoked at entry {at}",
                    e.seq
                ));
            }
        }
    }
    None
}

/// What `verify-log` found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogVerdict {
    pub valid: bool,
    pub entries: usize,
    pub reason: Option<String>,
    pub checkpoint: Option<String>,
}

/// What `verify-log` checks beyond the chain.
#[derive(Debug, Default)]
pub struct VerifyOptions<'a> {
    /// A checkpoint and the public key it must be signed with.
    pub checkpoint: Option<(&'a Checkpoint, &'a Path)>,
    /// Public keys of trusted witnesses.
    pub witness_keys: &'a [std::path::PathBuf],
    /// How many distinct trusted witnesses must have countersigned.
    pub witnesses: usize,
}

/// Verifies the chain and, when given, a checkpoint and its key: the log
/// must still hold the checkpointed head at the checkpointed position.
pub fn verify(path: &Path, cp: Option<(&Checkpoint, &Path)>) -> Result<LogVerdict> {
    verify_with(
        path,
        &VerifyOptions {
            checkpoint: cp,
            ..VerifyOptions::default()
        },
    )
}

/// [`verify`] with witnesses (v0.33). Also refuses an entry that relies on
/// a key revoked earlier in the log.
pub fn verify_with(path: &Path, opts: &VerifyOptions) -> Result<LogVerdict> {
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    verify_parsed(&read(path)?, opts)
}

/// [`verify_with`] on entries already read.
#[doc(hidden)]
pub fn verify_parsed(entries: &[Entry], opts: &VerifyOptions) -> Result<LogVerdict> {
    let n = match verify_entries(entries) {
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
    if let Some(why) = revoked_signature(entries) {
        return Ok(LogVerdict {
            valid: false,
            entries: n,
            reason: Some(why),
            checkpoint: None,
        });
    }
    let mut verdict = LogVerdict {
        valid: true,
        entries: n,
        reason: None,
        checkpoint: None,
    };
    if opts.witnesses > 0 && opts.checkpoint.is_none() {
        bail!("witnesses are counted on a checkpoint: give --checkpoint");
    }
    if let Some((c, key)) = opts.checkpoint {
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
        // Revocations logged inside the checkpointed range bind it: a key
        // revoked there may not vouch for the log.
        let revoked: std::collections::BTreeMap<String, u64> = revocations(entries)
            .into_iter()
            .filter(|(_, at)| *at < c.size)
            .collect();
        if let Some(at) = revoked.get(&c.key_id.to_ascii_lowercase()) {
            return Ok(fail(format!(
                "the checkpoint key {} was revoked at entry {at}",
                c.key_id
            )));
        }
        // The keys are read whether or not a number is required: one that
        // cannot be read was never looked at (1.0.0-rc.11 audit).
        let (signed, _) = countersigned(entries, c, opts.witness_keys)?;
        if signed < opts.witnesses {
            return Ok(fail(format!(
                "{signed} of the {} required witnesses countersigned the checkpoint",
                opts.witnesses
            )));
        }
        verdict.checkpoint = Some(format!("{}@{}", c.size, c.head));
    }
    Ok(verdict)
}

/// How many of the witnesses with these keys countersigned `c`, and how many
/// keys that are. A key counts once, and the log's own never, however its file
/// spells it: a signature verifies only under the one id of its key, so that
/// id stands for the key. One that the log revoked before `c` does not count.
pub fn countersigned(
    entries: &[Entry],
    c: &Checkpoint,
    witness_keys: &[std::path::PathBuf],
) -> Result<(usize, usize)> {
    let mut trusted = std::collections::BTreeMap::new();
    for k in witness_keys {
        trusted.insert(super::keys::public_key_id(k)?, k);
    }
    let own = c.key_id.to_ascii_lowercase();
    let revoked = revocations(entries);
    let mut seen = std::collections::BTreeSet::new();
    for w in &c.witnesses {
        let Some(k) = trusted.get(&w.key_id) else {
            continue;
        };
        let gone = revoked.get(&w.key_id).is_some_and(|at| *at < c.size);
        if w.key_id == own || seen.contains(&w.key_id) || gone {
            continue;
        }
        if crate::artifact::verify_message_ed25519(
            witness_message(c.size, &c.head, &w.signed_at).as_bytes(),
            &w.key_id,
            &w.signature_hex,
            k,
        )? {
            seen.insert(w.key_id.clone());
        }
    }
    Ok((seen.len(), trusted.len()))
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
